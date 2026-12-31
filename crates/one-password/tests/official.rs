//! 1Password's own library talks to the made-up app. So the pieces in `src/app/wire.rs` are held to what 1Password itself sends and understands, and
//! not only to what this crate thinks of them. It has passed with the library of 8.12.46.
//!
//! The library is `libop_sdk_ipc_client.so` out of the app's folder. It isn't in this repository, so the test is ignored without it. It always goes
//! to the name of the real app, so **this only runs in a network in which nobody else listens:**
//!
//! ```sh
//! bwrap --unshare-all --ro-bind /nix/store /nix/store --ro-bind FOLDER /app --ro-bind TEST /test --proc /proc --dev /dev --tmpfs /tmp \
//!   --setenv DOMA_1PASSWORD_LIBRARY /app/libop_sdk_ipc_client.so /test --ignored
//! ```

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_one_password::app::SOCKET;
use doma_one_password::app::fake::{ACCOUNT, MadeUp};
use serde_json::{Value, json};
use std::ffi::{CString, c_void};

type Send = extern "C" fn(*const u8, usize, *mut *mut u8, *mut usize, *mut usize) -> i32;
type Free = extern "C" fn(*mut u8, usize, usize);

struct Library {
    send: Send,
    free: Free,
}

impl Library {
    fn open(path: &str) -> Library {
        let named = |name: &str| CString::new(name).unwrap();
        // SAFETY: 1Password has published both functions with these types, in `onepassword-sdk-go`.
        unsafe {
            let library = libc::dlopen(named(path).as_ptr(), libc::RTLD_NOW);
            assert!(!library.is_null(), "{path} can't be loaded");
            let send = libc::dlsym(library, named("op_sdk_ipc_send_message").as_ptr());
            let free = libc::dlsym(library, named("op_sdk_ipc_free_response").as_ptr());
            assert!(!send.is_null() && !free.is_null());
            Library {
                send: std::mem::transmute::<*mut c_void, Send>(send),
                free: std::mem::transmute::<*mut c_void, Free>(free),
            }
        }
    }

    fn call(&self, kind: &str, payload: &Value) -> Result<Vec<u8>, String> {
        let payload = BASE64_STANDARD.encode(payload.to_string());
        let request = json!({ "kind": kind, "account_name": ACCOUNT, "payload": payload });
        let request = request.to_string();
        let (mut answer, mut length, mut size) = (std::ptr::null_mut(), 0, 0);
        let code = (self.send)(
            request.as_ptr(),
            request.len(),
            &mut answer,
            &mut length,
            &mut size,
        );
        assert_eq!(code, 0, "{kind}");
        // SAFETY: the library has just said so.
        let text = unsafe { std::slice::from_raw_parts(answer, length) }.to_vec();
        (self.free)(answer, length, size);
        let answer: Value = serde_json::from_slice(&text).unwrap();
        let bytes: Vec<u8> = match &answer["payload"] {
            Value::String(text) => BASE64_STANDARD.decode(text).unwrap(),
            numbers => serde_json::from_value(numbers.clone()).unwrap(),
        };
        match answer["success"] == true {
            true => Ok(bytes),
            false => Err(String::from_utf8(bytes).unwrap()),
        }
    }
}

#[test]
#[ignore = "needs the library of 1Password in DOMA_1PASSWORD_LIBRARY, and a network of its own"]
fn the_library_of_1password_talks_to_the_made_up_app() {
    let path = std::env::var("DOMA_1PASSWORD_LIBRARY").unwrap();
    let listeners = std::fs::read_to_string("/proc/net/unix").unwrap();
    assert_eq!(
        listeners.lines().count(),
        1,
        "somebody else is in this network"
    );
    let app = MadeUp::at(SOCKET.into());
    app.opens();
    let key = app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let library = Library::open(&path);
    let config = json!({ "integrationName": "Doma Keys", "integrationVersion": "1" });
    let id = library.call("init_client", &config).unwrap();
    let id: u64 = serde_json::from_slice(&id).unwrap();
    let invoke = |method: &str, parameters: Value| {
        let inside = json!({ "name": method, "parameters": parameters });
        library.call(
            "invoke",
            &json!({ "invocation": { "clientId": id, "parameters": inside } }),
        )
    };
    let vaults = invoke(
        "VaultsList",
        json!({ "params": { "decryptDetails": true } }),
    )
    .unwrap();
    let vaults: Value = serde_json::from_slice(&vaults).unwrap();
    assert_eq!(vaults[0]["title"], "Personal");
    // Both ways in several pieces, in both forms.
    for numbers in [false, true] {
        app.world().writes_numbers = numbers;
        let one = json!({ "vault_id": key.vault(), "item_id": key.item() });
        let item = invoke("ItemsGet", one.clone()).unwrap();
        let mut item: Value = serde_json::from_slice(&item).unwrap();
        let long = "x".repeat(1_700_000);
        item["notes"] = json!(long);
        invoke("ItemsPut", json!({ "item": item })).unwrap();
        let item: Value = serde_json::from_slice(&invoke("ItemsGet", one).unwrap()).unwrap();
        assert!(item["notes"] == long);
    }
    assert_eq!(
        invoke("Hologram", json!({})),
        Err("unknown method Hologram".into())
    );
}
