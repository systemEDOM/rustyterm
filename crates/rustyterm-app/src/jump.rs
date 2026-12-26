//! Per-target jump-host preferences stored in vault settings (`jump_chains`).
//!
//! Jump hosts are resolved to credentials only at connect time. This module
//! validates ordering constraints without touching any secret material.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Upper bound on intermediate hops; keeps connection latency and UI readable.
pub const MAX_JUMP_HOPS: usize = 8;
/// Settings key used in the vault `settings` table.
pub const JUMP_CHAINS_SETTINGS_KEY: &str = "jump_chains";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum JumpChainError {
    #[error("a jump chain can have at most {MAX_JUMP_HOPS} hops")]
    TooManyHops,
    #[error("a target host cannot be used as its own jump host")]
    SelfReference,
    #[error("a jump host appears more than once in the chain")]
    DuplicateHop,
}

/// Map of target host ID → ordered jump host IDs (nearest hop first).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct JumpChains(BTreeMap<Uuid, Vec<Uuid>>);

impl JumpChains {
    /// Parses settings JSON; invalid JSON or invalid entries fall back to an empty map.
    #[must_use]
    pub fn from_json_or_default(raw: &str) -> Self {
        let mut chains = serde_json::from_str::<Self>(raw).unwrap_or_default();
        chains.sanitize_shape();
        chains
    }

    /// Serializes to compact JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut clean = self.clone();
        clean.sanitize_shape();
        serde_json::to_string(&clean).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Returns the ordered jump host IDs for a target.
    #[must_use]
    pub fn get(&self, target: Uuid) -> &[Uuid] {
        self.0.get(&target).map_or(&[], Vec::as_slice)
    }

    /// Validates and stores a chain for `target`. An empty chain removes the entry.
    pub fn set(&mut self, target: Uuid, hops: Vec<Uuid>) -> Result<(), JumpChainError> {
        if hops.len() > MAX_JUMP_HOPS {
            return Err(JumpChainError::TooManyHops);
        }
        let mut seen = HashSet::with_capacity(hops.len());
        for hop in &hops {
            if *hop == target {
                return Err(JumpChainError::SelfReference);
            }
            if !seen.insert(*hop) {
                return Err(JumpChainError::DuplicateHop);
            }
        }
        if hops.is_empty() {
            self.0.remove(&target);
        } else {
            self.0.insert(target, hops);
        }
        Ok(())
    }

    /// Removes the routing preference for `target`.
    pub fn clear(&mut self, target: Uuid) -> bool {
        self.0.remove(&target).is_some()
    }

    /// Drops a deleted host both as a target and from every chain.
    pub fn remove_host(&mut self, host_id: Uuid) {
        self.0.remove(&host_id);
        for hops in self.0.values_mut() {
            hops.retain(|hop| *hop != host_id);
        }
        self.0.retain(|_, hops| !hops.is_empty());
    }

    /// Removes references to hosts that no longer exist in the vault and enforces caps.
    pub fn sanitize_with(&mut self, existing_hosts: &HashSet<Uuid>) {
        self.0.retain(|target, hops| {
            existing_hosts.contains(target)
                && !hops.is_empty()
                && hops.len() <= MAX_JUMP_HOPS
                && hops
                    .iter()
                    .all(|hop| *hop != *target && existing_hosts.contains(hop))
        });
        for hops in self.0.values_mut() {
            let mut seen = HashSet::new();
            hops.retain(|hop| seen.insert(*hop));
        }
    }

    fn sanitize_shape(&mut self) {
        self.0.retain(|target, hops| {
            hops.len() <= MAX_JUMP_HOPS && hops.iter().all(|hop| hop != target)
        });
        for hops in self.0.values_mut() {
            let mut seen = HashSet::new();
            hops.retain(|hop| seen.insert(*hop));
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_clear_and_limits() {
        let target = Uuid::now_v7();
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let mut chains = JumpChains::default();
        chains.set(target, vec![a, b]).expect("valid chain");
        assert_eq!(chains.get(target), &[a, b]);
        assert_eq!(
            chains.set(target, vec![a, a]),
            Err(JumpChainError::DuplicateHop)
        );
        assert_eq!(
            chains.set(target, vec![target]),
            Err(JumpChainError::SelfReference)
        );
        let too_many: Vec<Uuid> = (0..=MAX_JUMP_HOPS).map(|_| Uuid::now_v7()).collect();
        assert_eq!(
            chains.set(target, too_many),
            Err(JumpChainError::TooManyHops)
        );
        chains.set(target, Vec::new()).expect("empty removes");
        assert!(chains.get(target).is_empty());
        assert!(!chains.clear(target));
    }

    #[test]
    fn deleted_hosts_are_removed_everywhere() {
        let target = Uuid::now_v7();
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let mut chains = JumpChains::default();
        chains.set(target, vec![a, b]).expect("valid");
        chains.remove_host(a);
        assert_eq!(chains.get(target), &[b]);
        chains.remove_host(b);
        assert!(chains.is_empty());
    }

    #[test]
    fn sanitize_drops_entries_with_missing_targets_or_hops() {
        let target = Uuid::now_v7();
        let target_ok = Uuid::now_v7();
        let a = Uuid::now_v7();
        let missing = Uuid::now_v7();
        let mut chains = JumpChains::default();
        chains.set(target, vec![a, missing]).expect("valid");
        chains.set(target_ok, vec![a]).expect("valid");
        let existing: HashSet<Uuid> = [target, target_ok, a].into_iter().collect();
        chains.sanitize_with(&existing);
        // A broken chain is dropped entirely instead of silently bypassing a hop.
        assert!(chains.get(target).is_empty());
        assert_eq!(chains.get(target_ok), &[a]);
    }

    #[test]
    fn json_roundtrip_and_corrupt_input() {
        let target = Uuid::now_v7();
        let a = Uuid::now_v7();
        let mut chains = JumpChains::default();
        chains.set(target, vec![a]).expect("valid");
        let raw = chains.to_json();
        let parsed = JumpChains::from_json_or_default(&raw);
        assert_eq!(parsed.get(target), &[a]);
        assert!(JumpChains::from_json_or_default("not json").is_empty());
    }
}
