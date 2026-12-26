//! Domain types shared by every `RustyTerm` crate.
//!
//! This crate is deliberately free of I/O, cryptography, database and UI code.
//! It defines the vocabulary (hosts, keys, groups, snippets, forwards), natural
//! keys used for import/export de-duplication, and input validation.

#![forbid(unsafe_code)]

pub mod error;
pub mod ids;
pub mod model;
pub mod validate;

pub use error::{CoreError, CoreResult};
pub use ids::{new_id, now_millis};
pub use model::*;
pub use validate::*;

#[cfg(test)]
mod auth_material_tests {
    use super::*;

    #[test]
    fn host_auth_material_redacts_and_takes_parts() {
        let material = HostAuthMaterial::Key {
            key_id: new_id(),
            private_key_openssh: "PRIVATE-KEY-MATERIAL".into(),
            passphrase: Some("secret-passphrase".into()),
        };
        let debug = format!("{material:?}");
        assert!(!debug.contains("PRIVATE-KEY-MATERIAL"));
        assert!(!debug.contains("secret-passphrase"));
        let (kind, key, passphrase) = material.into_parts();
        assert_eq!(kind, HostAuthKind::Key);
        assert_eq!(key, "PRIVATE-KEY-MATERIAL");
        assert_eq!(passphrase.as_deref(), Some("secret-passphrase"));
    }
}
