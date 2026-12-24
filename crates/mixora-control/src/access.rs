use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::{HeaderMap, header};
use base64::Engine as _;
use mixora_core::Role;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// Someone who may control the show, and which part of it.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub name: String,
    pub password: String,
    pub role: Role,
}

impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "User({}, {})", self.name, self.role)
    }
}

/// Who may connect. With neither a password nor users, everyone may do everything.
#[derive(Clone, Default)]
pub struct Access {
    /// Makes anyone who knows it a director.
    pub password: Option<String>,
    pub users: Vec<User>,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("password", &self.password.is_some())
            .field("users", &self.users)
            .finish()
    }
}

/// Someone who is connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Operator {
    /// Empty for someone who gave no name.
    pub name: String,
    pub role: Role,
}

impl Access {
    /// Reads the users from a JSON file.
    pub fn new(password: Option<String>, users: Option<&Path>) -> Result<Self, String> {
        let Some(path) = users else {
            return Ok(Self {
                password,
                users: Vec::new(),
            });
        };
        let failed = |e: &dyn std::fmt::Display| format!("could not load {}: {e}", path.display());
        let text = std::fs::read_to_string(path).map_err(|e| failed(&e))?;
        let users: Vec<User> = serde_json::from_str(&text).map_err(|e| failed(&e))?;
        check(&users).map_err(|e| failed(&e))?;
        Ok(Self { password, users })
    }

    pub fn is_open(&self) -> bool {
        self.password.is_none() && self.users.is_empty()
    }

    pub(crate) fn enter(&self, name: &str, password: &str) -> Option<Operator> {
        let user = self.users.iter().find(|user| user.name == name);
        let same = |known: &str| same_bytes(known.as_bytes(), password.as_bytes());
        let role = match user {
            _ if self.is_open() => Role::Director,
            Some(user) if same(&user.password) => user.role,
            _ if self.password.as_deref().is_some_and(same) => Role::Director,
            _ => return None,
        };
        let name = name.to_owned();
        Some(Operator { name, role })
    }

    /// Reads HTTP Basic auth, or the shared password as a Bearer token.
    pub(crate) fn enter_with(&self, headers: &HeaderMap) -> Option<Operator> {
        if self.is_open() {
            return self.enter("", "");
        }
        let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
        if let Some(token) = value.strip_prefix("Bearer ") {
            return self.enter("", token);
        }
        let basic = value.strip_prefix("Basic ")?;
        let decoded = base64::engine::general_purpose::STANDARD.decode(basic.trim());
        let decoded = String::from_utf8(decoded.ok()?).ok()?;
        let (name, password) = decoded.split_once(':')?;
        self.enter(name, password)
    }
}

fn check(users: &[User]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    for User { name, password, .. } in users {
        // Browsers send "name:password".
        if name.trim().is_empty() || name.contains(':') {
            return Err(format!("{name:?} cannot be a user name"));
        }
        if password.trim().is_empty() {
            return Err(format!("{name} needs a password"));
        }
        if !names.insert(name) {
            return Err(format!("{name} is there twice"));
        }
    }
    if users.is_empty() {
        return Err("it has no users".into());
    }
    Ok(())
}

// Takes the same time wherever the bytes differ, so timing does not leak the password.
fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// Everyone who is connected now, in the order they came.
#[derive(Debug, Clone, Default)]
pub(crate) struct Present {
    next: Arc<AtomicU64>,
    operators: watch::Sender<Vec<(u64, Operator)>>,
}

impl Present {
    pub(crate) fn join(&self, operator: Operator) -> Presence {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        self.operators
            .send_modify(|all| all.push((number, operator)));
        Presence {
            number,
            present: self.clone(),
        }
    }

    pub(crate) fn watch(&self) -> watch::Receiver<Vec<(u64, Operator)>> {
        self.operators.subscribe()
    }

    pub(crate) fn list(&self) -> Vec<Operator> {
        let all = self.operators.borrow();
        all.iter().map(|(_, operator)| operator.clone()).collect()
    }
}

/// Leaves the list when dropped.
pub(crate) struct Presence {
    number: u64,
    present: Present,
}

impl Drop for Presence {
    fn drop(&mut self) {
        self.present
            .operators
            .send_modify(|all| all.retain(|&(number, _)| number != self.number));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, value.parse().unwrap());
        headers
    }

    fn basic(text: &str) -> HeaderMap {
        let text = base64::engine::general_purpose::STANDARD.encode(text);
        with(&format!("Basic {text}"))
    }

    fn user(name: &str, password: &str, role: Role) -> User {
        User {
            name: name.into(),
            password: password.into(),
            role,
        }
    }

    fn access() -> Access {
        Access {
            password: Some("s3cret".into()),
            users: vec![user("Ben", "faders", Role::Audio)],
        }
    }

    #[test]
    fn the_shared_password_makes_a_director() {
        for headers in [with("Bearer s3cret"), basic("op:s3cret"), basic(":s3cret")] {
            let operator = access().enter_with(&headers).unwrap();
            assert_eq!(operator.role, Role::Director);
        }
    }

    #[test]
    fn a_user_gets_their_own_role() {
        let ben = access().enter_with(&basic("Ben:faders")).unwrap();
        assert_eq!((ben.name.as_str(), ben.role), ("Ben", Role::Audio));
    }

    #[test]
    fn refuses_missing_or_wrong_passwords() {
        assert_eq!(access().enter_with(&HeaderMap::new()), None);
        for wrong in ["Bearer s3cre", "Bearer s3cret!", "Bearer faders"] {
            assert_eq!(access().enter_with(&with(wrong)), None, "{wrong}");
        }
        for wrong in ["s3cret", "Ben:", "Ben:Faders", "Anna:faders", "ben:faders"] {
            assert_eq!(access().enter_with(&basic(wrong)), None, "{wrong}");
        }
        assert_eq!(access().enter_with(&with("Basic not base64")), None);
        let users = Access {
            password: None,
            ..access()
        };
        assert_eq!(users.enter_with(&with("Bearer ")), None);
        assert!(users.enter_with(&basic("Ben:faders")).is_some());
    }

    #[test]
    fn users_need_a_name_of_their_own_and_a_password() {
        let ben = || user("Ben", "faders", Role::Audio);
        assert!(check(&[ben(), user("Anna", "x", Role::Viewer)]).is_ok());
        for wrong in [
            vec![],
            vec![ben(), ben()],
            vec![user("Ben", " ", Role::Audio)],
            vec![user("", "x", Role::Audio)],
            vec![user("a:b", "x", Role::Audio)],
        ] {
            assert!(check(&wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn passwords_are_not_printed() {
        let printed = format!("{:?}", access());
        assert!(!printed.contains("s3cret") && !printed.contains("faders"));
    }
}
