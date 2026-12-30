//! The keys and the sign-in tokens of the apps. They are in the Keychain on macOS and in the Secret Service on Linux,
//! never in Crewdy's own files, and never in the config of an agent. In test mode they are in the temp data folder.

use crate::harness::testing;
use crate::signin::Tokens;
use crate::{Result, data_dir, only_mine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// All that Crewdy keeps secret for one app.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Secrets {
    /// What the person typed, by its name.
    pub values: BTreeMap<String, String>,
    pub tokens: Option<Tokens>,
}

pub fn load(app: &str) -> Result<Secrets> {
    let text = if testing() { files()?.remove(app) } else { store::get(app)? };
    Ok(text.map(|text| serde_json::from_str(&text)).transpose()?.unwrap_or_default())
}

pub fn save(app: &str, secrets: &Secrets) -> Result<()> {
    let text = serde_json::to_string(secrets)?;
    if !testing() {
        return store::set(app, &text);
    }
    let mut all = files()?;
    all.insert(app.into(), text);
    save_files(&all)
}

pub fn remove(app: &str) -> Result<()> {
    if !testing() {
        return store::remove(app);
    }
    let mut all = files()?;
    all.remove(app);
    save_files(&all)
}

const TEST_FILE: &str = "test-secrets.json";

fn files() -> Result<BTreeMap<String, String>> {
    let text = std::fs::read(data_dir().join(TEST_FILE)).unwrap_or_else(|_| b"{}".into());
    Ok(serde_json::from_slice(&text)?)
}

fn save_files(all: &BTreeMap<String, String>) -> Result<()> {
    let path = data_dir().join(TEST_FILE);
    std::fs::write(&path, serde_json::to_vec(all)?)?;
    Ok(only_mine(&path)?)
}

/// The login keychain. macOS lets only the program that made an item read it with no question.
#[cfg(target_os = "macos")]
mod store {
    use crate::Result;
    use std::ffi::{c_char, c_void};
    use std::ptr::{null, null_mut};

    const SERVICE: &str = "com.whykothari.crewdy";
    const NOT_FOUND: i32 = -25300;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecKeychainFindGenericPassword(
            keychain: *const c_void,
            service_length: u32,
            service: *const c_char,
            account_length: u32,
            account: *const c_char,
            length: *mut u32,
            data: *mut *mut c_void,
            item: *mut *mut c_void,
        ) -> i32;
        fn SecKeychainAddGenericPassword(
            keychain: *const c_void,
            service_length: u32,
            service: *const c_char,
            account_length: u32,
            account: *const c_char,
            length: u32,
            data: *const c_void,
            item: *mut *mut c_void,
        ) -> i32;
        fn SecKeychainItemModifyAttributesAndData(item: *mut c_void, attributes: *const c_void, length: u32, data: *const c_void) -> i32;
        fn SecKeychainItemDelete(item: *mut c_void) -> i32;
        fn SecKeychainItemFreeContent(attributes: *mut c_void, data: *mut c_void) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(item: *mut c_void);
    }

    fn check(status: i32) -> Result<()> {
        if status == 0 { Ok(()) } else { Err(format!("The Keychain gave error {status}").into()) }
    }

    /// An item of the keychain, which this program must release.
    struct Item(*mut c_void);

    impl Drop for Item {
        fn drop(&mut self) {
            // SAFETY: `find` makes an `Item` only from a reference that the keychain gave to this program.
            unsafe { CFRelease(self.0) }
        }
    }

    fn find(account: &str) -> Result<Option<(Item, Vec<u8>)>> {
        let (mut length, mut data, mut item) = (0, null_mut(), null_mut());
        // SAFETY: each text goes with its own length, and the three results are valid places to write to.
        let status = unsafe {
            SecKeychainFindGenericPassword(
                null(),
                SERVICE.len() as u32,
                SERVICE.as_ptr().cast(),
                account.len() as u32,
                account.as_ptr().cast(),
                &mut length,
                &mut data,
                &mut item,
            )
        };
        if status == NOT_FOUND {
            return Ok(None);
        }
        check(status)?;
        let item = Item(item);
        if data.is_null() {
            return Ok(Some((item, Vec::new())));
        }
        // SAFETY: with no error, `data` holds `length` bytes until SecKeychainItemFreeContent, which runs once.
        let bytes = unsafe {
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), length as usize).to_vec();
            SecKeychainItemFreeContent(null_mut(), data);
            bytes
        };
        Ok(Some((item, bytes)))
    }

    pub fn get(account: &str) -> Result<Option<String>> {
        Ok(find(account)?.map(|(_, bytes)| String::from_utf8(bytes)).transpose()?)
    }

    pub fn set(account: &str, text: &str) -> Result<()> {
        // SAFETY: each text goes with its own length, and `item` lives through the call.
        check(match find(account)? {
            Some((item, _)) => unsafe {
                SecKeychainItemModifyAttributesAndData(item.0, null(), text.len() as u32, text.as_ptr().cast())
            },
            None => unsafe {
                SecKeychainAddGenericPassword(
                    null(),
                    SERVICE.len() as u32,
                    SERVICE.as_ptr().cast(),
                    account.len() as u32,
                    account.as_ptr().cast(),
                    text.len() as u32,
                    text.as_ptr().cast(),
                    null_mut(),
                )
            },
        })
    }

    pub fn remove(account: &str) -> Result<()> {
        // SAFETY: `item` lives through the call.
        find(account)?.map_or(Ok(()), |(item, _)| check(unsafe { SecKeychainItemDelete(item.0) }))
    }
}

/// The Secret Service, through `secret-tool`. The secret goes in through the standard input.
#[cfg(not(target_os = "macos"))]
mod store {
    use crate::Result;
    use std::io::Write;
    use std::process::Stdio;

    fn run(args: &[&str], account: &str, input: &str) -> Result<(bool, String)> {
        let mut child = crate::platform::command("secret-tool")
            .args(args)
            .args(["service", "crewdy", "account", account])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Install secret-tool (the package libsecret-tools), so that Crewdy can keep your sign-ins safe")?;
        child.stdin.take().ok_or("secret-tool has no input")?.write_all(input.as_bytes())?;
        let output = child.wait_with_output()?;
        Ok((output.status.success(), String::from_utf8(output.stdout)?))
    }

    pub fn get(account: &str) -> Result<Option<String>> {
        let (found, text) = run(&["lookup"], account, "")?;
        Ok(found.then_some(text))
    }

    pub fn set(account: &str, text: &str) -> Result<()> {
        if run(&["store", "--label=Crewdy"], account, text)?.0 { Ok(()) } else { Err("The secret store of this computer is locked or missing".into()) }
    }

    pub fn remove(account: &str) -> Result<()> {
        run(&["clear"], account, "").map(drop)
    }
}
