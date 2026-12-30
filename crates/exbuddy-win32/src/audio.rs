//! WASAPI 智能音量跟随（纯 Windows 公开音频会话接口，零注入）。
//!
//! 前台正在操作的 EVE 客户端保持 100% 音量，后台多开客户端自动静音或降至指定百分比。
//! 关闭或退出 EXBuddy 时自动将所有修改过的 EVE 音频会话恢复为 100% 取消静音。

use std::collections::HashSet;

use windows::Win32::Media::Audio::{
    IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, eMultimedia, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::Interface;

/// 按 PID 应用前后台音量跟随策略。
/// 返回本次成功触达的会话数。
pub fn apply_eve_volume_follow(
    eve_pids: &[u32],
    foreground_pid: Option<u32>,
    enabled: bool,
    background_percent: u8,
) -> usize {
    if eve_pids.is_empty() {
        return 0;
    }
    let pid_set: HashSet<u32> = eve_pids.iter().copied().collect();
    let bg_level = (background_percent.min(100) as f32) / 100.0;
    let mut touched = 0usize;

    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let did_init = init.is_ok();

        let _ = (|| -> windows::core::Result<()> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions: IAudioSessionEnumerator = manager.GetSessionEnumerator()?;
            let count = sessions.GetCount()?;

            for i in 0..count {
                let Ok(ctrl) = sessions.GetSession(i) else {
                    continue;
                };
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if !pid_set.contains(&pid) {
                    continue;
                }
                let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                if !enabled || foreground_pid == Some(pid) {
                    let _ = vol.SetMute(false, std::ptr::null());
                    let _ = vol.SetMasterVolume(1.0, std::ptr::null());
                } else if bg_level <= 0.001 {
                    let _ = vol.SetMute(true, std::ptr::null());
                } else {
                    let _ = vol.SetMute(false, std::ptr::null());
                    let _ = vol.SetMasterVolume(bg_level, std::ptr::null());
                }
                touched += 1;
            }
            Ok(())
        })();

        if did_init {
            CoUninitialize();
        }
    }
    touched
}
