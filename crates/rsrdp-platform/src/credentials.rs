//! Passwords in the OS keyring: Credential Manager on Windows, Secret Service on Linux.
//! Every call blocks and may show an unlock prompt, so keep it off the UI thread.
use rune::credentials::Credentials;
use uuid::Uuid;

const SERVICE: &str = "rsrdp-client";

fn account(id: Uuid) -> String {
    format!("machine/{id}")
}

pub fn save(id: Uuid, password: &str) -> Result<(), String> {
    let store = Credentials::system();
    store.write_account(SERVICE, &account(id), password.as_bytes()).map_err(|e| e.to_string())
}

pub fn load(id: Uuid) -> Result<String, String> {
    let found = Credentials::system().read_account(SERVICE, &account(id)).map_err(|e| e.to_string())?;
    let found = found.ok_or("none is stored for this machine")?;
    String::from_utf8(found.secret().to_vec()).map_err(|e| e.to_string())
}

pub fn forget(id: Uuid) -> Result<(), String> {
    Credentials::system().delete_account(SERVICE, &account(id)).map(|_| ()).map_err(|e| e.to_string())
}
