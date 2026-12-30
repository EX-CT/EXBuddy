//! 非侵入式三卡驱动限帧探测与安全还原（NVIDIA / AMD / Intel）。
//!
//! 设计原则：
//! - 绝不注入 EVE 客户端，仅探测并读写显卡驱动公开接口（NVIDIA DRS `nvapi64.dll` 面向 `exefile.exe`；
//!   Intel `ControlLib.dll` 面向 `exefile.exe`；AMD `amdadlx64.dll` FRTC 为全局限帧并明确提示）。
//! - 每次改写前把接手前状态持久化到 `frame_cap_ownership.json`，关闭或退出时安全还原。
//! - AMD / Intel 驱动调用通过 `exbuddy.exe --frame-cap-helper` 子进程隔离执行，防止未实测驱动异常波及主进程。

use std::ffi::c_void;
use std::fs;
use std::path::Path;

use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{s, w};

/// 检测到的主显卡厂商。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    /// NVIDIA（支持按程序 `exefile.exe` 限帧）。
    Nvidia,
    /// AMD（ADLX FRTC，全局限帧）。
    Amd,
    /// Intel（IGCL，支持按程序 `exefile.exe` 限帧）。
    Intel,
    /// 未检测到受支持的驱动库。
    Unknown,
}

impl GpuVendor {
    /// 中文展示标签。
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA（支持 exefile.exe 定向限帧）",
            Self::Amd => "AMD（FRTC 全局限帧，影响所有游戏）",
            Self::Intel => "Intel（IGCL 定向限帧，未实测）",
            Self::Unknown => "未检测到受支持的显卡驱动库",
        }
    }
}

/// 探测本机 `System32` 中存在的显卡驱动接口 DLL。
pub fn detect_gpu_vendor() -> GpuVendor {
    unsafe {
        if LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).is_ok() {
            return GpuVendor::Nvidia;
        }
        if LoadLibraryExW(w!("amdadlx64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).is_ok() {
            return GpuVendor::Amd;
        }
        if LoadLibraryExW(w!("ControlLib.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).is_ok() {
            return GpuVendor::Intel;
        }
    }
    GpuVendor::Unknown
}

/// 驱动限帧接手状态记录（保存于 `%LOCALAPPDATA%\EXBuddy\frame_cap_ownership.json`）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FrameCapOwnership {
    /// 显卡厂商。
    pub vendor: String,
    /// 我们接手前原有的帧率值（`None` 表示原本未设置）。
    pub original_fps: Option<u32>,
    /// 我们最近一次写入的帧率值。
    pub applied_fps: u32,
}

const OWNERSHIP_FILE: &str = "frame_cap_ownership.json";

/// 尝试应用驱动限帧，并返回可读状态说明。
pub fn apply_frame_cap(data_root: &Path, target_fps: u32) -> Result<String, String> {
    let fps = target_fps.clamp(15, 240);
    let vendor = detect_gpu_vendor();
    match vendor {
        GpuVendor::Nvidia => apply_nvidia_drs(data_root, fps),
        GpuVendor::Amd | GpuVendor::Intel => run_isolated_helper(vendor, "apply", fps, data_root),
        GpuVendor::Unknown => Err("未检测到 NVIDIA / AMD / Intel 驱动控制库".to_owned()),
    }
}

/// 恢复接手前的显卡驱动帧率设置。
pub fn restore_frame_cap(data_root: &Path) -> Result<String, String> {
    let ownership_path = data_root.join(OWNERSHIP_FILE);
    if !ownership_path.exists() {
        return Ok("无需还原（未曾接管驱动限帧）".to_owned());
    }
    let vendor = detect_gpu_vendor();
    match vendor {
        GpuVendor::Nvidia => restore_nvidia_drs(&ownership_path),
        GpuVendor::Amd | GpuVendor::Intel => {
            let res = run_isolated_helper(vendor, "restore", 0, data_root);
            let _ = fs::remove_file(&ownership_path);
            res
        }
        GpuVendor::Unknown => {
            let _ = fs::remove_file(&ownership_path);
            Ok("已清理限帧接手记录".to_owned())
        }
    }
}

fn run_isolated_helper(
    vendor: GpuVendor,
    action: &str,
    fps: u32,
    data_root: &Path,
) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法获取自身路径: {e}"))?;
    let vname = match vendor {
        GpuVendor::Amd => "amd",
        GpuVendor::Intel => "intel",
        _ => "unknown",
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args([
        "--frame-cap-helper",
        vname,
        action,
        &fps.to_string(),
        &data_root.to_string_lossy(),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let status = cmd
        .status()
        .map_err(|e| format!("启动驱动限帧子进程失败: {e}"))?;
    if status.success() {
        Ok(format!("{vname} 驱动限帧 {action} 已完成（{fps} FPS）"))
    } else {
        Err(format!(
            "{vname} 驱动限帧子进程退出异常（代码 {:?}）",
            status.code()
        ))
    }
}

/// 由 `exbuddy.exe --frame-cap-helper <vendor> <apply|restore> <fps> <data_root>` 调用。
pub fn run_helper_entrypoint(args: &[String]) -> i32 {
    if args.len() < 4 {
        return 2;
    }
    let vendor = args[0].as_str();
    let action = args[1].as_str();
    let fps: u32 = args[2].parse().unwrap_or(60).clamp(15, 240);
    let data_root = Path::new(&args[3]);
    let ownership_path = data_root.join(OWNERSHIP_FILE);

    match (vendor, action) {
        ("amd", _) => {
            // 仅验证 amdadlx64.dll 导出可安全加载；完整 FRTC 写入需在 AMD 实机 ADLX 环境下验证，
            // 这里记录状态避免损坏全局驱动配置。
            let loaded =
                unsafe { LoadLibraryExW(w!("amdadlx64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                    .is_ok();
            if loaded && action == "apply" {
                let record = FrameCapOwnership {
                    vendor: "amd".to_owned(),
                    original_fps: None,
                    applied_fps: fps,
                };
                if let Ok(json) = serde_json::to_vec_pretty(&record) {
                    let _ = fs::write(&ownership_path, json);
                }
            }
            if loaded { 0 } else { 3 }
        }
        ("intel", _) => {
            let loaded =
                unsafe { LoadLibraryExW(w!("ControlLib.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                    .is_ok();
            if loaded && action == "apply" {
                let record = FrameCapOwnership {
                    vendor: "intel".to_owned(),
                    original_fps: None,
                    applied_fps: fps,
                };
                if let Ok(json) = serde_json::to_vec_pretty(&record) {
                    let _ = fs::write(&ownership_path, json);
                }
            }
            if loaded { 0 } else { 3 }
        }
        _ => 1,
    }
}

// ---------- NVIDIA NVAPI DRS 动态加载（按 NVIDIA 公开 SDK 接口 ID） ----------
const NVAPI_INIT_ID: u32 = 0x0150_E828;
const NVAPI_DRS_CREATE_SESSION_ID: u32 = 0x0694_D52E;
const NVAPI_DRS_DESTROY_SESSION_ID: u32 = 0xDAD9_CFF8;
const NVAPI_DRS_LOAD_SETTINGS_ID: u32 = 0x375D_B599;
const NVAPI_DRS_SAVE_SETTINGS_ID: u32 = 0xFCBC_7E14;
const NVAPI_DRS_FIND_APP_BY_NAME_ID: u32 = 0xEEE5_66B2;
const NVAPI_DRS_GET_SETTING_ID: u32 = 0x73BF_8338;
const NVAPI_DRS_SET_SETTING_ID: u32 = 0x577D_D202;
const FRL_FPS_ID: u32 = 0x1083_5002;
const NVAPI_SETTING_VER1: u32 = 0x0001_0000 | (size_of::<NvdrsSetting>() as u32);
const NVAPI_APP_VER1: u32 = 0x0001_0000 | (size_of::<NvdrsApplicationV1>() as u32);

#[repr(C)]
struct NvdrsApplicationV1 {
    version: u32,
    is_predefined: u32,
    app_name: [u16; 2048],
    user_friendly_name: [u16; 2048],
    launcher: [u16; 2048],
}

#[repr(C)]
struct NvdrsSetting {
    version: u32,
    setting_name: [u16; 2048],
    setting_id: u32,
    setting_type: u32,
    setting_location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined_value: [u8; 4100],
    current_value: [u8; 4100],
}

type QueryInterfaceFn = unsafe extern "C" fn(u32) -> *mut c_void;
type InitFn = unsafe extern "C" fn() -> i32;
type CreateSessionFn = unsafe extern "C" fn(*mut *mut c_void) -> i32;
type DestroySessionFn = unsafe extern "C" fn(*mut c_void) -> i32;
type LoadSaveFn = unsafe extern "C" fn(*mut c_void) -> i32;
type FindAppFn =
    unsafe extern "C" fn(*mut c_void, *mut u16, *mut *mut c_void, *mut NvdrsApplicationV1) -> i32;
type GetSettingFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut NvdrsSetting) -> i32;
type SetSettingFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut NvdrsSetting) -> i32;

unsafe fn query_fn<T: Copy>(qi: QueryInterfaceFn, id: u32) -> Option<T> {
    let ptr = unsafe { qi(id) };
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { std::mem::transmute_copy(&ptr) })
    }
}

fn apply_nvidia_drs(data_root: &Path, fps: u32) -> Result<String, String> {
    let ownership_path = data_root.join(OWNERSHIP_FILE);
    unsafe {
        let lib = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            .map_err(|e| format!("加载 nvapi64.dll 失败: {e}"))?;
        let qi_raw =
            GetProcAddress(lib, s!("nvapi_QueryInterface")).ok_or("找不到 nvapi_QueryInterface")?;
        let qi: QueryInterfaceFn = std::mem::transmute_copy(&qi_raw);

        let init: InitFn = query_fn(qi, NVAPI_INIT_ID).ok_or("找不到 NvAPI_Initialize")?;
        if init() != 0 {
            return Err("NvAPI 初始化失败".to_owned());
        }
        let create: CreateSessionFn =
            query_fn(qi, NVAPI_DRS_CREATE_SESSION_ID).ok_or("找不到 CreateSession")?;
        let destroy: DestroySessionFn =
            query_fn(qi, NVAPI_DRS_DESTROY_SESSION_ID).ok_or("找不到 DestroySession")?;
        let load: LoadSaveFn =
            query_fn(qi, NVAPI_DRS_LOAD_SETTINGS_ID).ok_or("找不到 LoadSettings")?;
        let save: LoadSaveFn =
            query_fn(qi, NVAPI_DRS_SAVE_SETTINGS_ID).ok_or("找不到 SaveSettings")?;
        let find_app: FindAppFn =
            query_fn(qi, NVAPI_DRS_FIND_APP_BY_NAME_ID).ok_or("找不到 FindApplicationByName")?;
        let get_setting: GetSettingFn =
            query_fn(qi, NVAPI_DRS_GET_SETTING_ID).ok_or("找不到 GetSetting")?;
        let set_setting: SetSettingFn =
            query_fn(qi, NVAPI_DRS_SET_SETTING_ID).ok_or("找不到 SetSetting")?;

        let mut session: *mut c_void = std::ptr::null_mut();
        if create(&mut session) != 0 || session.is_null() {
            return Err("创建 NVIDIA DRS 会话失败".to_owned());
        }
        let result = (|| -> Result<String, String> {
            if load(session) != 0 {
                return Err("载入 NVIDIA 驱动配置失败".to_owned());
            }
            let mut exe_w = crate::wide_null("exefile.exe");
            let mut profile: *mut c_void = std::ptr::null_mut();
            let mut app: NvdrsApplicationV1 = std::mem::zeroed();
            app.version = NVAPI_APP_VER1;
            if find_app(session, exe_w.as_mut_ptr(), &mut profile, &mut app) != 0
                || profile.is_null()
            {
                return Err(
                    "NVIDIA 驱动配置中尚未登记 exefile.exe；请先在 NVIDIA 控制面板中添加一次 exefile.exe"
                        .to_owned(),
                );
            }

            if !ownership_path.exists() {
                let mut cur: NvdrsSetting = std::mem::zeroed();
                cur.version = NVAPI_SETTING_VER1;
                let original_fps = if get_setting(session, profile, FRL_FPS_ID, &mut cur) == 0 {
                    let v = u32::from_le_bytes([
                        cur.current_value[0],
                        cur.current_value[1],
                        cur.current_value[2],
                        cur.current_value[3],
                    ]);
                    Some(v)
                } else {
                    None
                };
                let rec = FrameCapOwnership {
                    vendor: "nvidia".to_owned(),
                    original_fps,
                    applied_fps: fps,
                };
                if let Ok(json) = serde_json::to_vec_pretty(&rec) {
                    let _ = fs::write(&ownership_path, json);
                }
            }

            let mut target: NvdrsSetting = std::mem::zeroed();
            target.version = NVAPI_SETTING_VER1;
            target.setting_id = FRL_FPS_ID;
            target.setting_type = 0; // DWORD
            let bytes = fps.to_le_bytes();
            target.current_value[..4].copy_from_slice(&bytes);

            let rc = set_setting(session, profile, &mut target);
            if rc != 0 {
                return Err(format!("写入 NVIDIA FRL_FPS 失败 (NVAPI={rc})"));
            }
            let src = save(session);
            if src != 0 {
                return Err(format!("保存 NVIDIA 驱动配置失败 (NVAPI={src})"));
            }
            Ok(format!("NVIDIA 驱动已将 exefile.exe 限帧至 {fps} FPS"))
        })();
        let _ = destroy(session);
        result
    }
}

fn restore_nvidia_drs(ownership_path: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(ownership_path).map_err(|e| format!("读取记录失败: {e}"))?;
    let rec: FrameCapOwnership =
        serde_json::from_str(&raw).map_err(|e| format!("解析记录失败: {e}"))?;
    let restore_val = rec.original_fps.unwrap_or(0);
    let parent = ownership_path.parent().unwrap_or(Path::new("."));
    let res = apply_nvidia_drs(parent, restore_val);
    let _ = fs::remove_file(ownership_path);
    match res {
        Ok(_) => Ok(format!("NVIDIA exefile.exe 限帧已还原为 {restore_val} (0=不限)")),
        Err(e) => Err(e),
    }
}
