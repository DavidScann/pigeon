//! The accounts this computer is logged in to, of which one is open at a time. What is secret of each lies in the
//! system's keyring, and here only where.

use crate::keep;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The entry in the keyring from when there was one account. That account keeps it.
const VAULT: &str = "https://pigeon.saltcute.moe/session";

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Account {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Its entry in the keyring.
    pub vault: String,
}

impl Account {
    /// The name comes with the inbox, so one that was never opened has none.
    pub fn shown(&self) -> &str { if self.name.is_empty() { "Facebook account" } else { &self.name } }
}

/// In the order they were added.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Accounts {
    #[serde(default)]
    pub open: String,
    #[serde(default)]
    pub all: Vec<Account>,
    #[serde(skip)]
    file: Option<PathBuf>,
}

impl Accounts {
    pub fn read() -> Self { keep::base().map(|base| Self::at(base.join("accounts.json"))).unwrap_or_default() }

    fn at(file: PathBuf) -> Self {
        let mut found: Self = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        if found.current().is_none() { found.open = found.all.first().map(|one| one.id.clone()).unwrap_or_default(); }
        found.file = Some(file);
        found
    }

    /// Made-up ones, never written.
    #[cfg(feature = "demo")]
    pub fn demo(all: &[(&str, &str)], open: &str) -> Self {
        Self { open: open.into(), all: all.iter().map(|(id, name)| Account { id: (*id).into(), name: (*name).into(), vault: String::new() }).collect(), file: None }
    }

    pub fn current(&self) -> Option<&Account> { self.of(&self.open) }

    pub fn of(&self, id: &str) -> Option<&Account> { self.all.iter().find(|one| one.id == id) }

    pub fn others(&self) -> impl Iterator<Item = &Account> { self.all.iter().filter(|one| one.id != self.open) }

    /// Where the login of the account to open lies.
    pub fn vault(&self) -> String { self.current().map_or_else(|| VAULT.to_owned(), |one| one.vault.clone()) }

    /// Where that of this one lies, or is to go.
    pub fn vault_of(&self, id: &str) -> String { self.of(id).map_or_else(|| format!("{VAULT}/{id}"), |one| one.vault.clone()) }

    /// This one is open from now on, also after a restart.
    pub fn opened(&mut self, id: &str, vault: &str) {
        self.open = id.into();
        self.added(id, vault);
    }

    pub fn added(&mut self, id: &str, vault: &str) {
        match self.all.iter_mut().find(|one| one.id == id) {
            Some(one) => one.vault = vault.into(),
            None => self.all.push(Account { id: id.into(), name: String::new(), vault: vault.into() }),
        }
        self.write();
    }

    pub fn named(&mut self, name: &str) {
        if self.file.is_none() { return; }
        let open = &self.open;
        let Some(one) = self.all.iter_mut().find(|one| one.id == *open && one.name != name) else { return };
        one.name = name.into();
        self.write();
    }

    /// Without the open one. The first of the others is next.
    pub fn forget_open(&mut self) {
        let open = std::mem::take(&mut self.open);
        self.all.retain(|one| one.id != open);
        self.open = self.all.first().map(|one| one.id.clone()).unwrap_or_default();
        self.write();
    }

    fn write(&self) {
        let Some(file) = &self.file else { return };
        let next = file.with_extension("next");
        let mut how = std::fs::OpenOptions::new();
        how.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        let _ = serde_json::to_vec(self).map_err(std::io::Error::from)
            .and_then(|bytes| std::io::Write::write_all(&mut how.open(&next)?, &bytes)).and_then(|()| std::fs::rename(&next, file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_added_opened_and_forgotten() {
        let file = std::env::temp_dir().join(format!("pigeon-accounts-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut accounts = Accounts::at(file.clone());
        assert_eq!(accounts.vault(), VAULT, "the login of an earlier version is found");
        accounts.opened("1", VAULT);
        assert_eq!(accounts.all[0].shown(), "Facebook account");
        accounts.named("Robin Hale");
        assert_eq!(accounts.all[0].shown(), "Robin Hale");
        let second = accounts.vault_of("2");
        assert_ne!(second, VAULT, "a login of its own");
        accounts.opened("2", &second);
        let again = Accounts::at(file.clone());
        assert_eq!((again.open.as_str(), again.all.len(), again.vault()), ("2", 2, second.clone()));
        assert_eq!(again.others().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["Robin Hale"]);
        assert_eq!(again.vault_of("1"), VAULT);
        accounts.opened("2", &second);
        assert_eq!(accounts.all.len(), 2, "logged in again, not twice");
        accounts.forget_open();
        assert_eq!(Accounts::at(file.clone()).open, "1", "the other one is next");
        accounts.forget_open();
        assert_eq!((accounts.all.len(), Accounts::at(file.clone()).vault().as_str()), (0, VAULT));
        std::fs::write(&file, br#"{"open":"9","all":[{"id":"3","vault":"v"}]}"#).unwrap();
        assert_eq!(Accounts::at(file.clone()).vault(), "v", "one that is not there is not opened");
        std::fs::remove_file(file).unwrap();
    }
}
