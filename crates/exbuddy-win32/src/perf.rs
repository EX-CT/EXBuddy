//! 进程性能采样（CPU / 内存 / PDH GPU 引擎占用）与后台 EcoQoS 效率模式调度（零注入）。

use std::collections::HashMap;
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetProcessTimes, NORMAL_PRIORITY_CLASS, OpenProcess,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
};
use windows::core::w;

/// 单个 EVE 进程的资源占用快照。
#[derive(Debug, Clone, PartialEq)]
pub struct ClientPerfSample {
    /// 进程 ID。
    pub pid: u32,
    /// CPU 占用百分比（按逻辑核归一化）。
    pub cpu_percent: f32,
    /// 常驻工作集内存（MB）。
    pub memory_mb: f32,
    /// 全局 GPU 引擎占用百分比（不可用时为 `None`）。
    pub gpu_percent: Option<f32>,
}

/// 跨采样周期保留 CPU 时间差分的采样器。
pub struct ProcessLoadSampler {
    prev_cpu: HashMap<u32, (u64, Instant)>,
    pdh_query: Option<(PDH_HQUERY, PDH_HCOUNTER)>,
    num_cpus: f64,
}

impl Default for ProcessLoadSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessLoadSampler {
    /// 创建性能采样器。
    pub fn new() -> Self {
        let num_cpus = std::thread::available_parallelism()
            .map(|n| n.get() as f64)
            .unwrap_or(1.0);
        let pdh_query = open_gpu_query();
        Self {
            prev_cpu: HashMap::new(),
            pdh_query,
            num_cpus,
        }
    }

    /// 采样指定 PID 集合的 CPU / 内存 / GPU 占用。
    pub fn sample(&mut self, pids: &[u32]) -> Vec<ClientPerfSample> {
        let now = Instant::now();
        let gpu = self.sample_total_gpu();
        let mut out = Vec::with_capacity(pids.len());
        let mut next_prev = HashMap::with_capacity(pids.len());

        for &pid in pids {
            let Some((cpu_ticks, mem_mb)) = read_cpu_and_mem(pid) else {
                continue;
            };
            let cpu_percent = if let Some((prev_ticks, prev_at)) = self.prev_cpu.get(&pid) {
                let elapsed = (now - *prev_at).as_secs_f64();
                if elapsed > 0.05 && cpu_ticks >= *prev_ticks {
                    let delta_secs = (cpu_ticks - *prev_ticks) as f64 / 10_000_000.0;
                    ((delta_secs / elapsed / self.num_cpus) * 100.0).clamp(0.0, 100.0) as f32
                } else {
                    0.0
                }
            } else {
                0.0
            };
            next_prev.insert(pid, (cpu_ticks, now));
            out.push(ClientPerfSample {
                pid,
                cpu_percent,
                memory_mb: mem_mb,
                gpu_percent: gpu,
            });
        }
        self.prev_cpu = next_prev;
        out
    }

    fn sample_total_gpu(&mut self) -> Option<f32> {
        let (query, counter) = self.pdh_query?;
        unsafe {
            if PdhCollectQueryData(query) != 0 {
                return None;
            }
            let mut val = PDH_FMT_COUNTERVALUE::default();
            if PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut val) != 0 {
                return None;
            }
            if val.CStatus == PDH_CSTATUS_VALID_DATA || val.CStatus == PDH_CSTATUS_NEW_DATA {
                Some((val.Anonymous.doubleValue as f32).clamp(0.0, 100.0))
            } else {
                None
            }
        }
    }
}

impl Drop for ProcessLoadSampler {
    fn drop(&mut self) {
        if let Some((query, _)) = self.pdh_query.take() {
            unsafe {
                let _ = PdhCloseQuery(query);
            }
        }
    }
}

fn open_gpu_query() -> Option<(PDH_HQUERY, PDH_HCOUNTER)> {
    let mut query = PDH_HQUERY::default();
    let mut counter = PDH_HCOUNTER::default();
    unsafe {
        if PdhOpenQueryW(None, 0, &mut query) != 0 {
            return None;
        }
        if PdhAddEnglishCounterW(
            query,
            w!("\\GPU Engine(*engtype_3D)\\Utilization Percentage"),
            0,
            &mut counter,
        ) != 0
        {
            let _ = PdhCloseQuery(query);
            return None;
        }
        let _ = PdhCollectQueryData(query);
    }
    Some((query, counter))
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn read_cpu_and_mem(pid: u32) -> Option<(u64, f32)> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let cpu_ok =
        unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }.is_ok();
    let mut mem = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let mem_ok = unsafe {
        K32GetProcessMemoryInfo(handle, &mut mem, size_of::<PROCESS_MEMORY_COUNTERS>() as u32)
    }
    .as_bool();
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !cpu_ok {
        return None;
    }
    let total_ticks = filetime_to_u64(kernel).saturating_add(filetime_to_u64(user));
    let mem_mb = if mem_ok {
        mem.WorkingSetSize as f32 / (1024.0 * 1024.0)
    } else {
        0.0
    };
    Some((total_ticks, mem_mb))
}

/// 对后台 EVE 进程应用公开 Windows EcoQoS（效率模式）与 `BELOW_NORMAL` 优先级，
/// 对前台客户端或关闭时恢复 `NORMAL_PRIORITY_CLASS` 并关闭 EcoQoS。
pub fn apply_background_scheduling(eve_pids: &[u32], foreground_pid: Option<u32>, enabled: bool) {
    for &pid in eve_pids {
        let is_bg = enabled && foreground_pid != Some(pid);
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) }) else {
            continue;
        };
        let priority = if is_bg {
            BELOW_NORMAL_PRIORITY_CLASS
        } else {
            NORMAL_PRIORITY_CLASS
        };
        unsafe {
            let _ = SetPriorityClass(handle, priority);
            let throttling = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: if is_bg {
                    PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                } else {
                    0
                },
            };
            let _ = SetProcessInformation(
                handle,
                ProcessPowerThrottling,
                (&raw const throttling).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
            let _ = CloseHandle(handle);
        }
    }
}
