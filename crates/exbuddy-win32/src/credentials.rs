//! Windows 凭据管理器封装：加密保存/读取/删除频道密码备忘与令牌。

use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::core::PCWSTR;

/// 将机密写入 Windows 凭据管理器。
pub fn write_secret(target: &str, secret: &str) -> Result<(), String> {
    let mut target_w = crate::wide_null(target);
    let mut blob = secret.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: windows::core::PWSTR(target_w.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| format!("写入 Windows 凭据失败: {e}"))
}

/// 从 Windows 凭据管理器读取机密。
pub fn read_secret(target: &str) -> Option<String> {
    let target_w = crate::wide_null(target);
    let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();
    unsafe {
        CredReadW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut cred_ptr).ok()?;
        if cred_ptr.is_null() {
            return None;
        }
        let cred = &*cred_ptr;
        let out = if cred.CredentialBlobSize > 0 && !cred.CredentialBlob.is_null() {
            let bytes =
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize);
            String::from_utf8(bytes.to_vec()).ok()
        } else {
            Some(String::new())
        };
        CredFree(cred_ptr.cast());
        out
    }
}

/// 从 Windows 凭据管理器删除指定机密。
pub fn delete_secret(target: &str) -> Result<(), String> {
    let target_w = crate::wide_null(target);
    unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, Some(0)) }
        .map_err(|e| format!("删除 Windows 凭据失败: {e}"))
}
