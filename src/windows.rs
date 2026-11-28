use anyhow::{Result, ensure};
use std::{ffi::c_void, io, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        DACL_SECURITY_INFORMATION, GetFileSecurityW, GetSecurityDescriptorControl,
        GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED,
        SetFileSecurityW, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

fn check(ok: i32) -> Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn user_sid() -> Result<String> {
    // TokenUser returns a structure followed by the SID in the same aligned buffer.
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let mut bytes = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut bytes);
        let mut buffer = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let result = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        );
        let err = check(result);
        CloseHandle(token);
        err?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut ptr = null_mut();
        check(ConvertSidToStringSidW(user.User.Sid, &mut ptr))?;
        let _owned = Local(ptr.cast());
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        Ok(String::from_utf16(std::slice::from_raw_parts(ptr, len))?)
    }
}

pub fn permissions(temp: &Path, original: &Path, private: bool) -> Result<()> {
    let dest = wide(temp);
    if private {
        let sddl: Vec<u16> = format!("D:P(A;;FA;;;{})(A;;FA;;;SY)", user_sid()?)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // Apply the protected DACL before writing private bytes to the temporary file.
        unsafe {
            let mut descriptor = null_mut();
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ))?;
            let _owned = Local(descriptor);
            check(SetFileSecurityW(
                dest.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            ))?;
        }
    } else if original.exists() {
        let src = wide(original);
        unsafe {
            let mut len = 0;
            GetFileSecurityW(
                src.as_ptr(),
                DACL_SECURITY_INFORMATION,
                null_mut(),
                0,
                &mut len,
            );
            ensure!(len > 0, "Cannot read original file permissions");
            let mut buffer = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
            let ptr = buffer.as_mut_ptr().cast();
            check(GetFileSecurityW(
                src.as_ptr(),
                DACL_SECURITY_INFORMATION,
                ptr,
                len,
                &mut len,
            ))?;
            let mut control = 0;
            let mut version = 0;
            check(GetSecurityDescriptorControl(
                ptr,
                &mut control,
                &mut version,
            ))?;
            let flags = if control & SE_DACL_PROTECTED != 0 {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                0
            };
            check(SetFileSecurityW(
                dest.as_ptr(),
                DACL_SECURITY_INFORMATION | flags,
                ptr,
            ))?;
        }
    }
    Ok(())
}

pub fn protect_nuget(value: &str) -> Result<String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::ptr::null;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr().cast_mut(),
    };
    unsafe {
        let mut encrypted = CRYPT_INTEGER_BLOB::default();
        check(CryptProtectData(
            &blob(value.as_bytes()),
            null(),
            &blob(b"NuGet"),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut encrypted,
        ))?;
        let _owned = Local(encrypted.pbData.cast());
        Ok(STANDARD.encode(std::slice::from_raw_parts(
            encrypted.pbData,
            encrypted.cbData as usize,
        )))
    }
}
