//! Only the MuMu index is public metadata. Windows stores the ID, password
//! and opt-in flag together in the current user's local credential vault.
use anyhow::{ensure, Context, Result};
use std::{ffi::c_void, io, ptr};

const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
const CRED_MAX_CREDENTIAL_BLOB_SIZE: usize = 2560;
const ERROR_NOT_FOUND: i32 = 1168;

// WinCred's CREDENTIALW. FILETIME is a pair of DWORDs, not an aligned u64.
#[repr(C)]
struct Credential {
    flags: u32,
    kind: u32,
    target: *const u16,
    comment: *const u16,
    last_written: [u32; 2],
    size: u32,
    blob: *mut u8,
    persist: u32,
    attribute_count: u32,
    attributes: *mut c_void,
    alias: *const u16,
    username: *const u16,
}

#[link(name = "advapi32")]
extern "system" {
    fn CredReadW(target: *const u16, kind: u32, flags: u32, row: *mut *mut Credential) -> i32;
    fn CredWriteW(row: *const Credential, flags: u32) -> i32;
    fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
    fn CredFree(buffer: *mut c_void);
}

pub struct Account {
    pub id: String,
    pub password: String,
    pub enabled: bool,
}

/// Also erase bytes left in unused capacity by edits or a previous clear().
pub fn wipe(value: &mut String) {
    value.clear();
    // SAFETY: the length remains zero. Each byte is within the allocation.
    for byte in unsafe { value.as_mut_vec() }.spare_capacity_mut() {
        unsafe { byte.as_mut_ptr().write_volatile(0) };
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        wipe(&mut self.id);
        wipe(&mut self.password);
    }
}

impl Account {
    fn validate(&self) -> Result<()> {
        ensure!(!self.id.trim().is_empty(), "กรุณากรอก ID");
        ensure!(!self.password.is_empty(), "กรุณากรอกรหัสผ่าน");
        ensure!(
            !self.id.contains(char::is_control) && !self.password.contains(char::is_control),
            "ID และรหัสผ่านต้องไม่มีอักขระควบคุมหรือขึ้นบรรทัดใหม่"
        );
        ensure!(
            self.id.len() + self.password.len() + 5 <= CRED_MAX_CREDENTIAL_BLOB_SIZE,
            "ID หรือรหัสผ่านยาวเกินไป"
        );
        Ok(())
    }

    // The generic blob is app-defined. Fail closed on an unknown version
    // or flag instead of accidentally enabling unattended login.
    fn decode(bytes: &[u8]) -> Result<Self> {
        const INVALID: &str = "ข้อมูลบัญชีไม่ถูกต้อง กรุณาบันทึกใหม่";
        let (enabled, body) = match bytes {
            [b'Q', b'R', b'1', b'0', rest @ ..] => (false, rest),
            [b'Q', b'R', b'1', b'1', rest @ ..] => (true, rest),
            _ => anyhow::bail!(INVALID),
        };
        let (id, password) = std::str::from_utf8(body)
            .ok()
            .and_then(|s| s.split_once('\0'))
            .context(INVALID)?;
        let account = Self {
            id: id.into(),
            password: password.into(),
            enabled,
        };
        account.validate()?;
        Ok(account)
    }
}

fn target(index: i32) -> Result<Vec<u16>> {
    ensure!(index >= 0, "หมายเลขจอไม่ถูกต้อง");
    Ok(format!("QuestRust/GhostSoulM/MuMu/{index}\0")
        .encode_utf16()
        .collect())
}

pub fn load(index: i32) -> Result<Option<Account>> {
    Ok(load_versioned(index)?.map(|(account, _)| account))
}

/// Workers can detect replacements during a long wait without retaining a password.
pub fn load_versioned(index: i32) -> Result<Option<(Account, [u32; 2])>> {
    read(&target(index)?)
}

pub fn save(index: i32, account: &Account) -> Result<()> {
    write(&target(index)?, account)
}

pub fn delete(index: i32) -> Result<()> {
    remove(&target(index)?)
}

fn read(name: &[u16]) -> Result<Option<(Account, [u32; 2])>> {
    assert_eq!(name.last(), Some(&0));
    let mut row = ptr::null_mut();
    if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut row) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_NOT_FOUND) {
            return Ok(None);
        }
        anyhow::bail!(
            "อ่านบัญชีจาก Windows ไม่สำเร็จ (รหัส {})",
            error.raw_os_error().unwrap_or(0)
        );
    }
    // CredReadW returns a single allocation including the writable blob.
    // Decode and erase that blob before freeing, even for invalid inputs.
    let record = unsafe { &*row };
    let size = record.size as usize;
    let result = if !record.blob.is_null() && (1..=CRED_MAX_CREDENTIAL_BLOB_SIZE).contains(&size) {
        let bytes = unsafe { std::slice::from_raw_parts_mut(record.blob, size) };
        let result = Account::decode(bytes);
        for byte in bytes {
            unsafe { ptr::write_volatile(byte, 0) };
        }
        result.map(|account| Some((account, record.last_written)))
    } else {
        Err(anyhow::anyhow!("ข้อมูลบัญชีไม่ถูกต้อง กรุณาบันทึกใหม่"))
    };
    unsafe { CredFree(row.cast()) };
    result
}

fn write(name: &[u16], account: &Account) -> Result<()> {
    assert_eq!(name.last(), Some(&0));
    account.validate()?;
    let mut blob = String::with_capacity(5 + account.id.len() + account.password.len());
    blob.push_str(if account.enabled { "QR11" } else { "QR10" });
    blob.push_str(&account.id);
    blob.push('\0');
    blob.push_str(&account.password);
    let row = Credential {
        kind: CRED_TYPE_GENERIC,
        target: name.as_ptr(),
        size: blob.len() as u32,
        blob: blob.as_mut_ptr(),
        persist: CRED_PERSIST_LOCAL_MACHINE,
        // The remaining fields are optional pointers and DWORDs.
        ..unsafe { std::mem::zeroed() }
    };
    let result = if unsafe { CredWriteW(&row, 0) } == 0 {
        let code = io::Error::last_os_error().raw_os_error().unwrap_or(0);
        Err(anyhow::anyhow!("บันทึกบัญชีลง Windows ไม่สำเร็จ (รหัส {code})"))
    } else {
        Ok(())
    };
    wipe(&mut blob);
    result
}

fn remove(name: &[u16]) -> Result<()> {
    assert_eq!(name.last(), Some(&0));
    if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_NOT_FOUND) {
            anyhow::bail!(
                "ลบบัญชีออกจาก Windows ไม่สำเร็จ (รหัส {})",
                error.raw_os_error().unwrap_or(0)
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_slots_and_validation() {
        assert!(target(-1).is_err());
        assert_ne!(target(2).unwrap(), target(3).unwrap());
        for bad in [
            "QR1Xuser\0pass",
            "QR11user",
            "QR11 \0pass",
            "QR10id\0",
            "QR11id\0a\0b",
            "QR11id\0p\n",
        ] {
            assert!(Account::decode(bad.as_bytes()).is_err());
        }
        let value = Account::decode("QR10ทดสอบ\0 !* ".as_bytes()).unwrap();
        assert!(!value.enabled && value.password == " !* ");
        let mut long = value;
        long.password = "x".repeat(CRED_MAX_CREDENTIAL_BLOB_SIZE);
        assert!(long.validate().is_err());
    }

    #[test]
    #[ignore = "creates a temporary, isolated Windows Credential Manager test entry"]
    fn windows_round_trip() -> Result<()> {
        let name: Vec<u16> = format!("QuestRust/Test/{:032x}\0", fastrand::u128(..))
            .encode_utf16()
            .collect();
        ensure!(read(&name)?.is_none(), "test slot exists");
        let result = (|| -> Result<()> {
            for enabled in [true, false] {
                let input = Account {
                    id: "ทดสอบ".into(),
                    password: " !%ทดสอบ ".into(),
                    enabled,
                };
                write(&name, &input)?;
                let (output, _) = read(&name)?.context("missing test slot")?;
                ensure!(
                    input.id == output.id
                        && input.password == output.password
                        && input.enabled == output.enabled,
                    "round trip mismatch"
                );
            }
            Ok(())
        })();
        remove(&name)?;
        ensure!(read(&name)?.is_none(), "test slot still present");
        result
    }
}
