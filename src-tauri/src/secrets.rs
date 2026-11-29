use keyring::Entry;

const SERVICE_NAME: &str = "de.fritzbox.app";
const PASSWORD_KEY: &str = "fritzbox-password";

fn entry() -> Result<Entry, String> {
    Entry::new(SERVICE_NAME, PASSWORD_KEY)
        .map_err(|e| format!("Keyring konnte nicht initialisiert werden: {e}"))
}

pub fn save_password(password: &str) -> Result<(), String> {
    entry()?
        .set_password(password)
        .map_err(|e| format!("Passwort konnte nicht im Windows-Tresor gespeichert werden: {e}"))
}

pub fn load_password() -> Result<Option<String>, String> {
    match entry()?.get_password() {
        Ok(pw) => Ok(Some(pw)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!(
            "Passwort konnte nicht aus dem Windows-Tresor gelesen werden: {e}"
        )),
    }
}

pub fn delete_password() -> Result<(), String> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!(
            "Passwort konnte nicht aus dem Windows-Tresor entfernt werden: {e}"
        )),
    }
}
