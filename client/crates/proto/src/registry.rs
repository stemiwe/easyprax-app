//! The device registry: an append-only, hash-linked chain of signed entries that says which
//! devices belong to a practice. The server stores and serves it but cannot forge it.
//!
//! # Chain rules (enforced by [`RegistryState`])
//! - Entry 0 is the **founding entry**: `add` of the first device as admin, signed by that
//!   device itself. It carries the [`RecoveryPublic`] key (derived from the recovery key) and a
//!   second signature made with that recovery key, which endorses the founding device.
//! - Every later entry has `seq` = previous + 1 and `prev_hash` = hash of the previous entry,
//!   and is signed either by a device that is an **active admin at that point** of the chain, or
//!   (only for adding one admin device after "set up with recovery key") by the **recovery key**.
//! - `add`: the device id and its signing key must be new (a revoked device is never re-added;
//!   it gets a new id and keys). `revoke`: the device must be active and at least one active
//!   admin must remain.
//! - The practice id is part of every signature and hash, so a chain cannot be moved to another
//!   practice.
//!
//! # How a client pins the founding entry
//! A valid-looking chain is not enough: the server could make up its own. A client therefore
//! passes a [`FoundingPin`] to [`Registry::verify`]:
//! - the **founding device** made the entry itself and stores its hash
//!   ([`RegistryState::founding_hash`]);
//! - a **paired device** gets the hash from the admin in the pairing offer, authenticated with
//!   the pairing secret ([`crate::pairing::PairingOffer`]) → [`FoundingPin::Hash`];
//! - a **recovering device** has only the recovery key → [`FoundingPin::Recovery`]: the founding
//!   entry must carry that recovery public key and its endorsement signature, which the server
//!   cannot make;
//! - every device then **persists the hash** and uses [`FoundingPin::Hash`] from then on.
//! - The **server** uses [`FoundingPin::Unpinned`] when a practice is created (it only checks
//!   that the chain is consistent) and [`RegistryState::apply`] for every appended entry.
//!
//! A client also persists the last [`RegistryHead`] it accepted and passes it to
//! [`Registry::verify`], so the server cannot serve an older (shorter) or a forked chain, e.g.
//! one without a revocation.
//!
//! Not covered here: a revoked device keeps the practice keys it had. Hiding *new* data from it
//! is the job of key rotation (design section 4), not of the registry.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    crypto,
    recovery::{RecoveryAuthKey, RecoveryPublic},
    DeviceId, DeviceKeys, DevicePublic, PracticeId,
};

const SIG_DOMAIN: &[u8] = b"easyprax registry v1";
const ENDORSE_DOMAIN: &[u8] = b"easyprax registry-founding v1";
const HASH_DOMAIN: &[u8] = b"easyprax registry-hash v1";

/// What an entry does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Adds a device.
    Add,
    /// Revokes a device.
    Revoke,
    /// Rotates the practice key epoch without revoking a device.
    Rotate,
}

/// What a device may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// May write changes, sign registry entries and wrap practice keys.
    Admin,
    /// May write changes only.
    Member,
}

/// Which key signed an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignedBy {
    /// The Ed25519 key of the device `by`.
    Device,
    /// The key derived from the recovery key (`by` is then the added device itself).
    Recovery,
}

/// One entry of the chain. Build entries with [`Registry`]; a hand-made one fails verification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryEntry {
    /// Position in the chain, from 0.
    pub seq: u64,
    /// Hash of the previous entry ([`RegistryEntry::hash`]); 32 zero bytes in the founding entry.
    #[serde(with = "crate::b64")]
    pub prev_hash: [u8; 32],
    /// Add or revoke.
    pub action: Action,
    /// The device added or revoked.
    pub device: DevicePublic,
    /// The device's role.
    pub role: Role,
    /// When the entry was made (Unix ms, the signer's clock; informational).
    pub at: u64,
    /// The signing device (for a recovery-signed entry: the added device).
    pub by: DeviceId,
    /// Which key signed.
    pub signed_by: SignedBy,
    /// Founding entry only: the public key derived from the recovery key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_pub: Option<RecoveryPublic>,
    /// Founding entry only: the recovery key's signature over the entry.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub recovery_signature: Option<[u8; 64]>,
    /// Rotation (`Revoke` or `Rotate`, since 0.4): the new practice key epoch (`current + 1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u32>,
    /// `Revoke` (since 0.4): highest valid `device_seq` accepted from the revoked device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_last_seq: Option<u64>,
    /// Rotation (since 0.4): SHA-256 of the new `wrap_rk` blob stored on the server.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub wrap_rk_hash: Option<[u8; 32]>,
    /// Rotation (since 0.4): SHA-256 of the new `key_ring` blob stored on the server.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub key_ring_hash: Option<[u8; 32]>,
    /// Signature by the key named in `signed_by`.
    #[serde(with = "crate::b64")]
    pub signature: [u8; 64],
}

impl RegistryEntry {
    /// The signed bytes: every field except the signatures, plus the practice id.
    fn signed_bytes(&self, practice_id: PracticeId) -> Vec<u8> {
        let mut b = Vec::with_capacity(280);
        b.extend_from_slice(practice_id.as_bytes());
        b.extend_from_slice(&self.seq.to_be_bytes());
        b.extend_from_slice(&self.prev_hash);
        b.push(match self.action {
            Action::Add => 1,
            Action::Revoke => 2,
            Action::Rotate => 3,
        });
        b.extend_from_slice(&self.device.canonical_bytes());
        b.push(match self.role {
            Role::Admin => 1,
            Role::Member => 2,
        });
        b.extend_from_slice(&self.at.to_be_bytes());
        b.extend_from_slice(self.by.as_bytes());
        b.push(match self.signed_by {
            SignedBy::Device => 1,
            SignedBy::Recovery => 2,
        });
        match &self.recovery_pub {
            Some(key) => {
                b.push(1);
                b.extend_from_slice(&key.0);
            }
            None => b.push(0),
        }
        // Optional v2 extension fields (0.4+): omitted when all None so existing 0.1-0.3 entries keep identical bytes.
        if self.epoch.is_some()
            || self.revoked_last_seq.is_some()
            || self.wrap_rk_hash.is_some()
            || self.key_ring_hash.is_some()
        {
            b.push(2);
            match self.epoch {
                Some(e) => {
                    b.push(1);
                    b.extend_from_slice(&e.to_be_bytes());
                }
                None => b.push(0),
            }
            match self.revoked_last_seq {
                Some(seq) => {
                    b.push(1);
                    b.extend_from_slice(&seq.to_be_bytes());
                }
                None => b.push(0),
            }
            match &self.wrap_rk_hash {
                Some(h) => {
                    b.push(1);
                    b.extend_from_slice(h);
                }
                None => b.push(0),
            }
            match &self.key_ring_hash {
                Some(h) => {
                    b.push(1);
                    b.extend_from_slice(h);
                }
                None => b.push(0),
            }
        }
        b
    }

    /// Hash of the entry (fields, signatures and practice id): the `prev_hash` of the next one,
    /// and for entry 0 the value clients pin.
    pub fn hash(&self, practice_id: PracticeId) -> [u8; 32] {
        let recovery_signature: &[u8] = match &self.recovery_signature {
            Some(sig) => sig,
            None => &[],
        };
        crypto::sha256(&[
            HASH_DOMAIN,
            &self.signed_bytes(practice_id),
            &[recovery_signature.len() as u8],
            recovery_signature,
            &self.signature,
        ])
    }
}

/// Why a chain or an entry was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// No entries at all.
    #[error("registry is empty")]
    Empty,
    /// Entry 0 is not a well-formed founding entry.
    #[error("invalid founding entry: {0}")]
    BadFounding(&'static str),
    /// The founding entry is not the pinned one (other hash or other recovery key).
    #[error("founding entry does not match the pinned one")]
    FoundingMismatch,
    /// The chain is shorter than, or differs from, the one accepted before.
    #[error("registry was rolled back or forked")]
    Rollback,
    /// `seq` is not the previous one + 1 (gap, repeat or reordering).
    #[error("entry has seq {got}, expected {expected}")]
    BadSeq {
        /// The seq the next entry must have.
        expected: u64,
        /// The seq found.
        got: u64,
    },
    /// `prev_hash` is not the hash of the previous entry.
    #[error("entry {seq} does not link to the previous entry")]
    BadPrevHash {
        /// The entry.
        seq: u64,
    },
    /// The signature is invalid.
    #[error("entry {seq} has an invalid signature")]
    BadSignature {
        /// The entry.
        seq: u64,
    },
    /// The signer is unknown, revoked or not an admin at this point of the chain.
    #[error("entry {seq} is not signed by an active admin device")]
    SignerNotAdmin {
        /// The entry.
        seq: u64,
    },
    /// The entry has a form that is never valid (e.g. a recovery-signed revoke).
    #[error("entry {seq} is malformed: {reason}")]
    BadEntry {
        /// The entry.
        seq: u64,
        /// What is wrong.
        reason: &'static str,
    },
    /// The device id or signing key was added before.
    #[error("entry {seq} adds a device that is already in the registry")]
    DuplicateDevice {
        /// The entry.
        seq: u64,
    },
    /// The device to revoke is not active (unknown, already revoked, or other keys).
    #[error("entry {seq} revokes a device that is not active")]
    NotActive {
        /// The entry.
        seq: u64,
    },
    /// The entry would revoke the last active admin.
    #[error("entry {seq} would leave the practice without an admin device")]
    LastAdmin {
        /// The entry.
        seq: u64,
    },
}

/// How the caller knows which founding entry is the right one (see the module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundingPin {
    /// The stored hash of the founding entry ([`RegistryState::founding_hash`]).
    Hash([u8; 32]),
    /// First contact with only the recovery key: the founding entry must be endorsed by it.
    Recovery(RecoveryPublic),
    /// No pin: only for the server, which just checks consistency. Never use in a client.
    Unpinned,
}

/// Position and hash of the newest entry; clients persist it to detect rollbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryHead {
    /// `seq` of the newest entry.
    pub seq: u64,
    /// Its hash.
    #[serde(with = "crate::b64")]
    pub hash: [u8; 32],
}

/// A device as the registry knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceRecord {
    /// Its public keys.
    pub public: DevicePublic,
    /// Its role.
    pub role: Role,
    /// `seq` of the entry that added it.
    pub added_seq: u64,
    /// `seq` of the entry that revoked it, if any.
    pub revoked_seq: Option<u64>,
    /// Highest valid `device_seq` of this device at revocation time, if bound in the revoke entry.
    pub revoked_last_seq: Option<u64>,
}

impl DeviceRecord {
    /// Not revoked.
    pub fn is_active(&self) -> bool {
        self.revoked_seq.is_none()
    }

    /// Active and admin.
    pub fn is_admin(&self) -> bool {
        self.is_active() && self.role == Role::Admin
    }
}

/// The verified result of a chain: who is in the practice. Only obtainable through
/// verification ([`Registry::verify`], [`RegistryState::from_founding`] + [`RegistryState::apply`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryState {
    practice_id: PracticeId,
    devices: BTreeMap<DeviceId, DeviceRecord>,
    recovery_pub: RecoveryPublic,
    founding_hash: [u8; 32],
    head: RegistryHead,
    current_epoch: u32,
    epoch_seq: BTreeMap<u32, u64>,
    wrap_rk_hash: Option<[u8; 32]>,
    key_ring_hash: Option<[u8; 32]>,
}

impl RegistryState {
    /// Verifies a founding entry against the pin and starts a state from it.
    pub fn from_founding(
        entry: &RegistryEntry,
        practice_id: PracticeId,
        pin: &FoundingPin,
    ) -> Result<Self, RegistryError> {
        use RegistryError::BadFounding;
        if entry.seq != 0 {
            return Err(RegistryError::BadSeq { expected: 0, got: entry.seq });
        }
        if entry.prev_hash != [0; 32] {
            return Err(RegistryError::BadPrevHash { seq: 0 });
        }
        if entry.action != Action::Add || entry.role != Role::Admin {
            return Err(BadFounding("must add an admin device"));
        }
        if entry.signed_by != SignedBy::Device || entry.by != entry.device.device_id {
            return Err(BadFounding("must be signed by the founding device"));
        }
        if entry.epoch.is_some()
            || entry.revoked_last_seq.is_some()
            || entry.wrap_rk_hash.is_some()
            || entry.key_ring_hash.is_some()
        {
            return Err(BadFounding("rotation fields not allowed in founding entry"));
        }
        let (Some(recovery_pub), Some(recovery_signature)) =
            (entry.recovery_pub, entry.recovery_signature)
        else {
            return Err(BadFounding("recovery key missing"));
        };
        let signed = entry.signed_bytes(practice_id);
        crypto::verify(&entry.device.sign_pub, SIG_DOMAIN, &[&signed], &entry.signature)
            .map_err(|_| RegistryError::BadSignature { seq: 0 })?;
        crypto::verify(&recovery_pub.0, ENDORSE_DOMAIN, &[&signed], &recovery_signature)
            .map_err(|_| RegistryError::BadSignature { seq: 0 })?;
        let hash = entry.hash(practice_id);
        let pinned = match pin {
            FoundingPin::Hash(expected) => crypto::ct_eq(expected, &hash),
            FoundingPin::Recovery(expected) => *expected == recovery_pub,
            FoundingPin::Unpinned => true,
        };
        if !pinned {
            return Err(RegistryError::FoundingMismatch);
        }
        let record = DeviceRecord {
            public: entry.device,
            role: Role::Admin,
            added_seq: 0,
            revoked_seq: None,
            revoked_last_seq: None,
        };
        Ok(Self {
            practice_id,
            devices: BTreeMap::from([(entry.device.device_id, record)]),
            recovery_pub,
            founding_hash: hash,
            head: RegistryHead { seq: 0, hash },
            current_epoch: crate::FIRST_EPOCH,
            epoch_seq: BTreeMap::from([(crate::FIRST_EPOCH, 0)]),
            wrap_rk_hash: None,
            key_ring_hash: None,
        })
    }

    /// Verifies the next entry and applies it. On an error the state is unchanged. The server
    /// calls this for every entry of `POST /registry`.
    pub fn apply(&mut self, entry: &RegistryEntry) -> Result<(), RegistryError> {
        let seq = self.head.seq + 1;
        if entry.seq != seq {
            return Err(RegistryError::BadSeq { expected: seq, got: entry.seq });
        }
        if entry.prev_hash != self.head.hash {
            return Err(RegistryError::BadPrevHash { seq });
        }
        if entry.recovery_pub.is_some() || entry.recovery_signature.is_some() {
            return Err(RegistryError::BadEntry { seq, reason: "recovery key outside the founding entry" });
        }
        let signed = entry.signed_bytes(self.practice_id);
        let signer_key = match entry.signed_by {
            SignedBy::Device => {
                let signer = self.devices.get(&entry.by).filter(|d| d.is_admin());
                signer.ok_or(RegistryError::SignerNotAdmin { seq })?.public.sign_pub
            }
            SignedBy::Recovery => {
                if entry.action != Action::Add
                    || entry.role != Role::Admin
                    || entry.by != entry.device.device_id
                {
                    return Err(RegistryError::BadEntry {
                        seq,
                        reason: "the recovery key may only add one admin device",
                    });
                }
                self.recovery_pub.0
            }
        };
        crypto::verify(&signer_key, SIG_DOMAIN, &[&signed], &entry.signature)
            .map_err(|_| RegistryError::BadSignature { seq })?;

        let id = entry.device.device_id;
        match entry.action {
            Action::Add => {
                if entry.epoch.is_some()
                    || entry.revoked_last_seq.is_some()
                    || entry.wrap_rk_hash.is_some()
                    || entry.key_ring_hash.is_some()
                {
                    return Err(RegistryError::BadEntry {
                        seq,
                        reason: "rotation fields are not allowed on add",
                    });
                }
                let key_known =
                    self.devices.values().any(|d| d.public.sign_pub == entry.device.sign_pub);
                if key_known || self.devices.contains_key(&id) {
                    return Err(RegistryError::DuplicateDevice { seq });
                }
                let record = DeviceRecord {
                    public: entry.device,
                    role: entry.role,
                    added_seq: seq,
                    revoked_seq: None,
                    revoked_last_seq: None,
                };
                self.devices.insert(id, record);
            }
            Action::Revoke => {
                let target = self.devices.get(&id).filter(|d| d.is_active());
                let target = *target.ok_or(RegistryError::NotActive { seq })?;
                if target.public != entry.device || target.role != entry.role {
                    return Err(RegistryError::NotActive { seq });
                }
                if let Some(new_epoch) = entry.epoch {
                    if new_epoch != self.current_epoch + 1 {
                        return Err(RegistryError::BadEntry {
                            seq,
                            reason: "epoch must be current_epoch + 1",
                        });
                    }
                } else if entry.wrap_rk_hash.is_some() || entry.key_ring_hash.is_some() {
                    return Err(RegistryError::BadEntry {
                        seq,
                        reason: "key hashes require a new epoch",
                    });
                }
                let other_admins = self.devices.values().filter(|d| d.is_admin() && d.public.device_id != id);
                if other_admins.count() == 0 {
                    return Err(RegistryError::LastAdmin { seq });
                }
                let slot = self.devices.get_mut(&id).expect("checked above");
                slot.revoked_seq = Some(seq);
                slot.revoked_last_seq = entry.revoked_last_seq;
                if let Some(new_epoch) = entry.epoch {
                    self.current_epoch = new_epoch;
                    self.epoch_seq.insert(new_epoch, seq);
                    self.wrap_rk_hash = entry.wrap_rk_hash;
                    self.key_ring_hash = entry.key_ring_hash;
                }
            }
            Action::Rotate => {
                if entry.signed_by != SignedBy::Device || entry.role != Role::Admin || entry.revoked_last_seq.is_some() {
                    return Err(RegistryError::BadEntry {
                        seq,
                        reason: "rotate must be signed by an admin device without revoked_last_seq",
                    });
                }
                let signer = self.devices.get(&entry.by).filter(|d| d.is_admin()).ok_or(RegistryError::SignerNotAdmin { seq })?;
                if entry.device != signer.public {
                    return Err(RegistryError::BadEntry {
                        seq,
                        reason: "rotate device must match signer",
                    });
                }
                if entry.epoch != Some(self.current_epoch + 1) {
                    return Err(RegistryError::BadEntry {
                        seq,
                        reason: "rotate must advance epoch by 1",
                    });
                }
                self.current_epoch += 1;
                self.epoch_seq.insert(self.current_epoch, seq);
                self.wrap_rk_hash = entry.wrap_rk_hash;
                self.key_ring_hash = entry.key_ring_hash;
            }
        }
        self.head = RegistryHead { seq, hash: entry.hash(self.practice_id) };
        Ok(())
    }

    /// Current practice key epoch committed by the registry (starts at [`crate::FIRST_EPOCH`]).
    pub fn current_epoch(&self) -> u32 {
        self.current_epoch
    }

    /// Registry entry `seq` that introduced `epoch`, if any.
    pub fn epoch_seq(&self, epoch: u32) -> Option<u64> {
        self.epoch_seq.get(&epoch).copied()
    }

    /// SHA-256 of the `wrap_rk` blob committed by the newest rotation entry, if any.
    pub fn wrap_rk_hash(&self) -> Option<[u8; 32]> {
        self.wrap_rk_hash
    }

    /// SHA-256 of the `key_ring` blob committed by the newest rotation entry, if any.
    pub fn key_ring_hash(&self) -> Option<[u8; 32]> {
        self.key_ring_hash
    }

    /// The practice this registry belongs to.
    pub fn practice_id(&self) -> PracticeId {
        self.practice_id
    }

    /// Hash of the founding entry: persist it and pass it as [`FoundingPin::Hash`] next time.
    pub fn founding_hash(&self) -> [u8; 32] {
        self.founding_hash
    }

    /// The newest entry: persist it and pass it to [`Registry::verify`] next time.
    pub fn head(&self) -> RegistryHead {
        self.head
    }

    /// The public key derived from the recovery key (the server checks recovery logins with it).
    pub fn recovery_public(&self) -> RecoveryPublic {
        self.recovery_pub
    }

    /// A device that is or was in the registry (also revoked ones: their old changes stay valid).
    pub fn device(&self, id: DeviceId) -> Option<&DeviceRecord> {
        self.devices.get(&id)
    }

    /// A device that is in the registry and not revoked.
    pub fn active_device(&self, id: DeviceId) -> Option<&DeviceRecord> {
        self.device(id).filter(|d| d.is_active())
    }

    /// Whether the device may currently write changes and log in.
    pub fn is_active(&self, id: DeviceId) -> bool {
        self.active_device(id).is_some()
    }

    /// Whether the device may currently sign registry entries and wrap keys.
    pub fn is_admin(&self, id: DeviceId) -> bool {
        self.device(id).is_some_and(DeviceRecord::is_admin)
    }

    /// All devices ever added, revoked ones included.
    pub fn devices(&self) -> impl Iterator<Item = &DeviceRecord> {
        self.devices.values()
    }

    /// The devices that are not revoked.
    pub fn active(&self) -> impl Iterator<Item = &DeviceRecord> {
        self.devices.values().filter(|d| d.is_active())
    }
}

/// Verifies chains and builds entries.
pub struct Registry;

impl Registry {
    /// Verifies a whole chain as fetched from the server and returns who is in the practice.
    ///
    /// `pin` says which founding entry to accept, `known_head` is the newest entry this device
    /// accepted before (`None` on first contact): the chain must contain exactly that entry,
    /// otherwise [`RegistryError::Rollback`].
    pub fn verify(
        entries: &[RegistryEntry],
        practice_id: PracticeId,
        pin: &FoundingPin,
        known_head: Option<&RegistryHead>,
    ) -> Result<RegistryState, RegistryError> {
        let (first, rest) = entries.split_first().ok_or(RegistryError::Empty)?;
        let mut state = RegistryState::from_founding(first, practice_id, pin)?;
        let check_known = |state: &RegistryState| match known_head {
            Some(known) if known.seq == state.head.seq && known.hash != state.head.hash => {
                Err(RegistryError::Rollback)
            }
            _ => Ok(()),
        };
        check_known(&state)?;
        for entry in rest {
            state.apply(entry)?;
            check_known(&state)?;
        }
        if known_head.is_some_and(|known| known.seq > state.head.seq) {
            return Err(RegistryError::Rollback);
        }
        Ok(state)
    }

    /// The first entry of a new practice: `device` as admin, signed by itself and endorsed by
    /// the recovery key. `at` is the current time in Unix ms.
    pub fn founding(
        practice_id: PracticeId,
        device: &DeviceKeys,
        recovery: &RecoveryAuthKey,
        at: u64,
    ) -> RegistryEntry {
        let mut entry = RegistryEntry {
            seq: 0,
            prev_hash: [0; 32],
            action: Action::Add,
            device: device.public(),
            role: Role::Admin,
            at,
            by: device.device_id(),
            signed_by: SignedBy::Device,
            recovery_pub: Some(recovery.public()),
            recovery_signature: None,
            epoch: None,
            revoked_last_seq: None,
            wrap_rk_hash: None,
            key_ring_hash: None,
            signature: [0; 64],
        };
        let signed = entry.signed_bytes(practice_id);
        entry.recovery_signature = Some(recovery.sign(ENDORSE_DOMAIN, &[&signed]));
        entry.signature = device.sign(SIG_DOMAIN, &[&signed]);
        entry
    }

    /// The next entry, adding `new_device` with `role`, signed by the admin device `admin`.
    /// Fails if the entry would not be valid on top of `state` (signer not an admin, duplicate).
    pub fn add_device(
        state: &RegistryState,
        admin: &DeviceKeys,
        new_device: DevicePublic,
        role: Role,
        at: u64,
    ) -> Result<RegistryEntry, RegistryError> {
        let by = admin.device_id();
        Self::next(state, Action::Add, new_device, role, at, by, SignedBy::Device, |signed| {
            admin.sign(SIG_DOMAIN, &[signed])
        })
    }

    /// The next entry, revoking the active device `device_id`, signed by the admin device
    /// `admin`. (Follow it with a key rotation; see design section 4.)
    pub fn revoke_device(
        state: &RegistryState,
        admin: &DeviceKeys,
        device_id: DeviceId,
        at: u64,
    ) -> Result<RegistryEntry, RegistryError> {
        let seq = state.head.seq + 1;
        let target = *state.active_device(device_id).ok_or(RegistryError::NotActive { seq })?;
        let by = admin.device_id();
        Self::next(state, Action::Revoke, target.public, target.role, at, by, SignedBy::Device, |signed| {
            admin.sign(SIG_DOMAIN, &[signed])
        })
    }

    /// Revokes `device_id` and commits the new practice key epoch (`current_epoch + 1`),
    /// the revoked device's last valid `device_seq`, and the SHA-256 hashes of `wrap_rk` and `key_ring`.
    #[allow(clippy::too_many_arguments)]
    pub fn revoke_and_rotate(
        state: &RegistryState,
        admin: &DeviceKeys,
        device_id: DeviceId,
        revoked_last_seq: u64,
        new_epoch: u32,
        wrap_rk_hash: [u8; 32],
        key_ring_hash: [u8; 32],
        at: u64,
    ) -> Result<RegistryEntry, RegistryError> {
        let seq = state.head.seq + 1;
        let target = *state.active_device(device_id).ok_or(RegistryError::NotActive { seq })?;
        let mut entry = RegistryEntry {
            seq,
            prev_hash: state.head.hash,
            action: Action::Revoke,
            device: target.public,
            role: target.role,
            at,
            by: admin.device_id(),
            signed_by: SignedBy::Device,
            recovery_pub: None,
            recovery_signature: None,
            epoch: Some(new_epoch),
            revoked_last_seq: Some(revoked_last_seq),
            wrap_rk_hash: Some(wrap_rk_hash),
            key_ring_hash: Some(key_ring_hash),
            signature: [0; 64],
        };
        entry.signature = admin.sign(SIG_DOMAIN, &[&entry.signed_bytes(state.practice_id)]);
        state.clone().apply(&entry)?;
        Ok(entry)
    }

    /// Advances the practice key epoch (`current_epoch + 1`) without revoking a device, committing
    /// the SHA-256 hashes of the new `wrap_rk` and `key_ring` blobs.
    pub fn rotate_key(
        state: &RegistryState,
        admin: &DeviceKeys,
        new_epoch: u32,
        wrap_rk_hash: [u8; 32],
        key_ring_hash: [u8; 32],
        at: u64,
    ) -> Result<RegistryEntry, RegistryError> {
        let mut entry = RegistryEntry {
            seq: state.head.seq + 1,
            prev_hash: state.head.hash,
            action: Action::Rotate,
            device: admin.public(),
            role: Role::Admin,
            at,
            by: admin.device_id(),
            signed_by: SignedBy::Device,
            recovery_pub: None,
            recovery_signature: None,
            epoch: Some(new_epoch),
            revoked_last_seq: None,
            wrap_rk_hash: Some(wrap_rk_hash),
            key_ring_hash: Some(key_ring_hash),
            signature: [0; 64],
        };
        entry.signature = admin.sign(SIG_DOMAIN, &[&entry.signed_bytes(state.practice_id)]);
        state.clone().apply(&entry)?;
        Ok(entry)
    }

    /// The next entry, adding `new_device` as admin, signed with the recovery key ("set up with
    /// recovery key" on a new device).
    pub fn add_recovered_device(
        state: &RegistryState,
        recovery: &RecoveryAuthKey,
        new_device: DevicePublic,
        at: u64,
    ) -> Result<RegistryEntry, RegistryError> {
        let by = new_device.device_id;
        Self::next(state, Action::Add, new_device, Role::Admin, at, by, SignedBy::Recovery, |signed| {
            recovery.sign(SIG_DOMAIN, &[signed])
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn next(
        state: &RegistryState,
        action: Action,
        device: DevicePublic,
        role: Role,
        at: u64,
        by: DeviceId,
        signed_by: SignedBy,
        sign: impl FnOnce(&[u8]) -> [u8; 64],
    ) -> Result<RegistryEntry, RegistryError> {
        let mut entry = RegistryEntry {
            seq: state.head.seq + 1,
            prev_hash: state.head.hash,
            action,
            device,
            role,
            at,
            by,
            signed_by,
            recovery_pub: None,
            recovery_signature: None,
            epoch: None,
            revoked_last_seq: None,
            wrap_rk_hash: None,
            key_ring_hash: None,
            signature: [0; 64],
        };
        entry.signature = sign(&entry.signed_bytes(state.practice_id));
        state.clone().apply(&entry)?;
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RecoveryKey;

    const T: u64 = 1_700_000_000_000;

    struct Practice {
        id: PracticeId,
        rk: RecoveryKey,
        founder: DeviceKeys,
        entries: Vec<RegistryEntry>,
        state: RegistryState,
    }

    impl Practice {
        fn new() -> Self {
            let (id, rk, founder) = (PracticeId::new(), RecoveryKey::generate(), DeviceKeys::generate());
            let entry = Registry::founding(id, &founder, &RecoveryAuthKey::derive(&rk), T);
            let state = RegistryState::from_founding(&entry, id, &FoundingPin::Unpinned).unwrap();
            Self { id, rk, founder, entries: vec![entry], state }
        }

        fn push(&mut self, entry: RegistryEntry) {
            self.state.apply(&entry).unwrap();
            self.entries.push(entry);
        }

        fn add(&mut self, admin: &DeviceKeys, role: Role) -> DeviceKeys {
            let device = DeviceKeys::generate();
            let entry = Registry::add_device(&self.state, admin, device.public(), role, T).unwrap();
            self.push(entry);
            device
        }

        fn pin(&self) -> FoundingPin {
            FoundingPin::Hash(self.state.founding_hash())
        }

        fn verify(&self, entries: &[RegistryEntry]) -> Result<RegistryState, RegistryError> {
            Registry::verify(entries, self.id, &self.pin(), None)
        }

        /// Signs an arbitrary entry as `signer`, bypassing the checks of the builders.
        fn forge(&self, mut entry: RegistryEntry, signer: &DeviceKeys) -> RegistryEntry {
            entry.signature = signer.sign(SIG_DOMAIN, &[&entry.signed_bytes(self.id)]);
            entry
        }

        fn raw_add(&self, device: DevicePublic, role: Role, by: DeviceId) -> RegistryEntry {
            RegistryEntry {
                seq: self.state.head.seq + 1,
                prev_hash: self.state.head.hash,
                action: Action::Add,
                device,
                role,
                at: T,
                by,
                signed_by: SignedBy::Device,
                recovery_pub: None,
                recovery_signature: None,
                epoch: None,
                revoked_last_seq: None,
                wrap_rk_hash: None,
                key_ring_hash: None,
                signature: [0; 64],
            }
        }
    }

    #[test]
    fn valid_chain() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        let phone = p.add(&founder, Role::Admin);
        let member = p.add(&phone, Role::Member);
        let revoke = Registry::revoke_device(&p.state, &phone, member.device_id(), T + 1).unwrap();
        p.push(revoke);

        let state = p.verify(&p.entries).unwrap();
        assert_eq!(state, p.state);
        assert_eq!(state.practice_id(), p.id);
        assert_eq!(state.head().seq, 3);
        assert_eq!(state.devices().count(), 3);
        assert_eq!(state.active().count(), 2);
        assert!(state.is_admin(founder.device_id()) && state.is_admin(phone.device_id()));
        assert!(!state.is_active(member.device_id()) && !state.is_admin(member.device_id()));
        let record = state.device(member.device_id()).unwrap();
        assert_eq!((record.added_seq, record.revoked_seq, record.role), (2, Some(3), Role::Member));
        assert_eq!(record.public, member.public());
        assert!(state.active_device(member.device_id()).is_none());
        assert!(state.device(DeviceId::new()).is_none());
        assert_eq!(state.recovery_public(), RecoveryAuthKey::derive(&p.rk).public());

        // The JSON form verifies as well.
        let json = serde_json::to_string(&p.entries).unwrap();
        let parsed: Vec<RegistryEntry> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, p.entries);
        assert_eq!(p.verify(&parsed).unwrap(), state);
        assert_eq!(Registry::verify(&[], p.id, &p.pin(), None).unwrap_err(), RegistryError::Empty);
    }

    #[test]
    fn forged_entries_are_rejected() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        let phone = p.add(&founder, Role::Member);
        let good = p.entries.clone();

        // Any changed field breaks the signature.
        let mutations: Vec<fn(&mut RegistryEntry)> = vec![
            |e| e.role = Role::Admin,
            |e| e.at += 1,
            |e| e.device.x_pub[0] ^= 1,
            |e| e.device.sign_pub[0] ^= 1,
            |e| e.device.device_id = DeviceId::new(),
            |e| e.signature[5] ^= 1,
        ];
        for mutate in mutations {
            let mut chain = good.clone();
            mutate(&mut chain[1]);
            assert_eq!(p.verify(&chain).unwrap_err(), RegistryError::BadSignature { seq: 1 });
        }
        let mut chain = good.clone();
        chain[1].action = Action::Revoke;
        assert!(p.verify(&chain).is_err());

        // The server adds its own device, claiming the founder signed it.
        let evil = DeviceKeys::generate();
        let fake = p.forge(p.raw_add(evil.public(), Role::Admin, founder.device_id()), &evil);
        let mut chain = good.clone();
        chain.push(fake);
        assert_eq!(p.verify(&chain).unwrap_err(), RegistryError::BadSignature { seq: 2 });

        // An unknown device signs for itself.
        let fake = p.forge(p.raw_add(evil.public(), Role::Admin, evil.device_id()), &evil);
        let mut chain = good.clone();
        chain.push(fake);
        assert_eq!(p.verify(&chain).unwrap_err(), RegistryError::SignerNotAdmin { seq: 2 });

        // A forged recovery-signed add (signed with a device key or another recovery key).
        let mut fake = p.raw_add(evil.public(), Role::Admin, evil.device_id());
        fake.signed_by = SignedBy::Recovery;
        let by_device = p.forge(fake.clone(), &evil);
        let other_rk = RecoveryAuthKey::derive(&RecoveryKey::generate());
        fake.signature = other_rk.sign(SIG_DOMAIN, &[&fake.signed_bytes(p.id)]);
        for fake in [by_device, fake] {
            let mut chain = good.clone();
            chain.push(fake);
            assert_eq!(p.verify(&chain).unwrap_err(), RegistryError::BadSignature { seq: 2 });
        }
        // A later entry may not carry a recovery key.
        let mut fake = p.raw_add(evil.public(), Role::Admin, founder.device_id());
        fake.recovery_pub = Some(other_rk.public());
        let mut chain = good.clone();
        chain.push(p.forge(fake, &founder));
        assert!(matches!(p.verify(&chain).unwrap_err(), RegistryError::BadEntry { seq: 2, .. }));

        let _ = phone;
        assert!(p.verify(&good).is_ok());
    }

    #[test]
    fn non_admin_signer_is_rejected() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        let member = p.add(&founder, Role::Member);
        let new = DeviceKeys::generate();

        assert_eq!(
            Registry::add_device(&p.state, &member, new.public(), Role::Member, T).unwrap_err(),
            RegistryError::SignerNotAdmin { seq: 2 }
        );
        assert_eq!(
            Registry::revoke_device(&p.state, &member, founder.device_id(), T).unwrap_err(),
            RegistryError::SignerNotAdmin { seq: 2 }
        );
        // The same with a correctly signed, hand-made entry in a fetched chain.
        let entry = p.forge(p.raw_add(new.public(), Role::Admin, member.device_id()), &member);
        let mut chain = p.entries.clone();
        chain.push(entry);
        assert_eq!(p.verify(&chain).unwrap_err(), RegistryError::SignerNotAdmin { seq: 2 });
    }

    #[test]
    fn reordered_chain_and_gaps_are_rejected() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        p.add(&founder, Role::Admin);
        p.add(&founder, Role::Member);
        p.add(&founder, Role::Member);
        let good = p.entries.clone();

        let mut reordered = good.clone();
        reordered.swap(1, 2);
        assert_eq!(p.verify(&reordered).unwrap_err(), RegistryError::BadSeq { expected: 1, got: 2 });
        let mut reordered = good.clone();
        reordered.swap(0, 1);
        assert!(p.verify(&reordered).is_err());

        let mut gap = good.clone();
        gap.remove(2);
        assert_eq!(p.verify(&gap).unwrap_err(), RegistryError::BadSeq { expected: 2, got: 3 });
        let mut no_founding = good.clone();
        no_founding.remove(0);
        assert_eq!(p.verify(&no_founding).unwrap_err(), RegistryError::BadSeq { expected: 0, got: 1 });
        let mut repeated = good.clone();
        repeated.insert(2, good[1].clone());
        assert_eq!(p.verify(&repeated).unwrap_err(), RegistryError::BadSeq { expected: 2, got: 1 });

        // Renumbered to hide the gap: seq is signed.
        let mut renumbered = gap.clone();
        renumbered[2].seq = 2;
        assert!(p.verify(&renumbered).is_err());
        // Renumbered and re-signed by an admin, but linked to the wrong predecessor.
        let mut relinked = gap;
        relinked[2].seq = 2;
        relinked[2] = p.forge(relinked[2].clone(), &founder);
        assert_eq!(p.verify(&relinked).unwrap_err(), RegistryError::BadPrevHash { seq: 2 });

        // A fork: two different entries with the same seq never share a successor.
        let mut q = Practice { entries: good[..2].to_vec(), state: p.verify(&good[..2]).unwrap(), id: p.id, rk: p.rk.clone(), founder: DeviceKeys::from_vault_bytes(&founder.to_vault_bytes()).unwrap() };
        q.add(&founder, Role::Member);
        let mut mixed = q.entries.clone();
        mixed.push(good[3].clone());
        assert_eq!(p.verify(&mixed).unwrap_err(), RegistryError::BadPrevHash { seq: 3 });
        assert!(p.verify(&good).is_ok());
    }

    #[test]
    fn revoked_device_cannot_sign_later() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        let laptop = p.add(&founder, Role::Admin);
        let before_revoke = p.state.clone();
        let entry = Registry::revoke_device(&p.state, &founder, laptop.device_id(), T).unwrap();
        p.push(entry);

        let new = DeviceKeys::generate();
        assert_eq!(
            Registry::add_device(&p.state, &laptop, new.public(), Role::Admin, T).unwrap_err(),
            RegistryError::SignerNotAdmin { seq: 3 }
        );
        let entry = p.forge(p.raw_add(new.public(), Role::Admin, laptop.device_id()), &laptop);
        let mut chain = p.entries.clone();
        chain.push(entry);
        assert_eq!(p.verify(&chain).unwrap_err(), RegistryError::SignerNotAdmin { seq: 3 });

        // It cannot be revoked twice, re-added, or un-revoke itself by revoking the founder.
        assert_eq!(
            Registry::revoke_device(&p.state, &founder, laptop.device_id(), T).unwrap_err(),
            RegistryError::NotActive { seq: 3 }
        );
        assert_eq!(
            Registry::add_device(&p.state, &founder, laptop.public(), Role::Member, T).unwrap_err(),
            RegistryError::DuplicateDevice { seq: 3 }
        );
        // An entry it signed while still admin stays valid in the history.
        let mut earlier = Practice { entries: p.entries[..2].to_vec(), state: before_revoke, id: p.id, rk: p.rk.clone(), founder: DeviceKeys::from_vault_bytes(&founder.to_vault_bytes()).unwrap() };
        let tablet = earlier.add(&laptop, Role::Member);
        let entry = Registry::revoke_device(&earlier.state, &founder, laptop.device_id(), T).unwrap();
        earlier.push(entry);
        let state = p.verify(&earlier.entries).unwrap();
        assert!(state.is_active(tablet.device_id()) && !state.is_active(laptop.device_id()));
    }

    #[test]
    fn duplicate_add_and_last_admin() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        let phone = p.add(&founder, Role::Member);
        assert_eq!(
            Registry::add_device(&p.state, &founder, phone.public(), Role::Admin, T).unwrap_err(),
            RegistryError::DuplicateDevice { seq: 2 }
        );
        assert_eq!(
            Registry::add_device(&p.state, &founder, founder.public(), Role::Admin, T).unwrap_err(),
            RegistryError::DuplicateDevice { seq: 2 }
        );
        // Known signing key under a new device id.
        let mut clone = phone.public();
        clone.device_id = DeviceId::new();
        assert_eq!(
            Registry::add_device(&p.state, &founder, clone, Role::Member, T).unwrap_err(),
            RegistryError::DuplicateDevice { seq: 2 }
        );
        // A replayed add entry in a fetched chain.
        let mut chain = p.entries.clone();
        let mut replay = chain[1].clone();
        replay.seq = 2;
        replay.prev_hash = p.state.head.hash;
        chain.push(p.forge(replay, &founder));
        assert_eq!(p.verify(&chain).unwrap_err(), RegistryError::DuplicateDevice { seq: 2 });

        assert_eq!(
            Registry::revoke_device(&p.state, &founder, founder.device_id(), T).unwrap_err(),
            RegistryError::LastAdmin { seq: 2 }
        );
        // A failed apply leaves the state untouched.
        let before = p.state.clone();
        let bad = p.forge(p.raw_add(phone.public(), Role::Admin, founder.device_id()), &founder);
        assert!(p.state.apply(&bad).is_err());
        assert_eq!(p.state, before);
    }

    #[test]
    fn recovery_signed_add_is_accepted() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        p.add(&founder, Role::Member);

        // New device, only the recovery sheet: verify the chain pinned by the recovery key.
        let recovery = RecoveryAuthKey::derive(&p.rk);
        let pin = FoundingPin::Recovery(recovery.public());
        let state = Registry::verify(&p.entries, p.id, &pin, None).unwrap();
        let new = DeviceKeys::generate();
        let entry = Registry::add_recovered_device(&state, &recovery, new.public(), T).unwrap();
        assert_eq!((entry.signed_by, entry.role, entry.by), (SignedBy::Recovery, Role::Admin, new.device_id()));
        p.push(entry);

        // Every other device accepts it and the new device is a full admin.
        let state = p.verify(&p.entries).unwrap();
        assert!(state.is_admin(new.device_id()));
        let lost = Registry::revoke_device(&state, &new, founder.device_id(), T).unwrap();
        p.push(lost);
        assert!(!p.verify(&p.entries).unwrap().is_active(founder.device_id()));

        // The recovery key can do nothing else.
        let other = DeviceKeys::generate();
        for (action, role) in [(Action::Add, Role::Member), (Action::Revoke, Role::Admin)] {
            let mut e = p.raw_add(other.public(), role, other.device_id());
            e.action = action;
            e.signed_by = SignedBy::Recovery;
            e.signature = recovery.sign(SIG_DOMAIN, &[&e.signed_bytes(p.id)]);
            assert!(matches!(p.state.clone().apply(&e).unwrap_err(), RegistryError::BadEntry { .. }));
        }
        // A recovery login proof is not a registry signature.
        let mut e = p.raw_add(other.public(), Role::Admin, other.device_id());
        e.signed_by = SignedBy::Recovery;
        e.signature = recovery.proof(p.id, &[0; 32]);
        assert!(matches!(p.state.clone().apply(&e).unwrap_err(), RegistryError::BadSignature { .. }));

        // A wrong recovery key does not get past the pin.
        let wrong = RecoveryAuthKey::derive(&RecoveryKey::generate());
        assert_eq!(
            Registry::verify(&p.entries, p.id, &FoundingPin::Recovery(wrong.public()), None).unwrap_err(),
            RegistryError::FoundingMismatch
        );
    }

    #[test]
    fn wrong_practice_id_is_rejected() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        p.add(&founder, Role::Admin);
        let other = PracticeId::new();
        for pin in [FoundingPin::Unpinned, p.pin(), FoundingPin::Recovery(p.state.recovery_public())] {
            assert_eq!(
                Registry::verify(&p.entries, other, &pin, None).unwrap_err(),
                RegistryError::BadSignature { seq: 0 }
            );
        }
        // An entry signed for another practice by the same admin device does not fit either.
        let q_state = {
            let entry = Registry::founding(other, &founder, &RecoveryAuthKey::derive(&p.rk), T);
            RegistryState::from_founding(&entry, other, &FoundingPin::Unpinned).unwrap()
        };
        let mut foreign = Registry::add_device(&q_state, &founder, DeviceKeys::generate().public(), Role::Admin, T).unwrap();
        foreign.seq = p.state.head.seq + 1;
        foreign.prev_hash = p.state.head.hash;
        assert!(p.state.clone().apply(&foreign).is_err());
    }

    #[test]
    fn founding_pin_and_server_made_chains() {
        let p = Practice::new();
        // The server (knows the recovery public key) makes up its own founding device.
        let evil = DeviceKeys::generate();
        let mut fake = Registry::founding(p.id, &evil, &RecoveryAuthKey::derive(&RecoveryKey::generate()), T);
        fake.recovery_pub = Some(p.state.recovery_public());
        let fake = p.forge(fake, &evil);
        // Self-consistent device signature, but the recovery endorsement cannot be made.
        for pin in [FoundingPin::Unpinned, p.pin(), FoundingPin::Recovery(p.state.recovery_public())] {
            assert_eq!(
                Registry::verify(std::slice::from_ref(&fake), p.id, &pin, None).unwrap_err(),
                RegistryError::BadSignature { seq: 0 }
            );
        }
        // A fully valid chain of another founder is consistent, but not the pinned one.
        let other = Registry::founding(p.id, &evil, &RecoveryAuthKey::derive(&RecoveryKey::generate()), T);
        assert!(Registry::verify(std::slice::from_ref(&other), p.id, &FoundingPin::Unpinned, None).is_ok());
        for pin in [p.pin(), FoundingPin::Recovery(p.state.recovery_public())] {
            assert_eq!(
                Registry::verify(std::slice::from_ref(&other), p.id, &pin, None).unwrap_err(),
                RegistryError::FoundingMismatch
            );
        }
        // Malformed founding entries.
        let founder = &p.founder;
        let recovery = RecoveryAuthKey::derive(&p.rk);
        let good = Registry::founding(p.id, founder, &recovery, T);
        let resign = |mut e: RegistryEntry| {
            let signed = e.signed_bytes(p.id);
            if e.recovery_signature.is_some() {
                e.recovery_signature = Some(recovery.sign(ENDORSE_DOMAIN, &[&signed]));
            }
            e.signature = founder.sign(SIG_DOMAIN, &[&signed]);
            e
        };
        let mut e = good.clone();
        e.role = Role::Member;
        assert!(matches!(RegistryState::from_founding(&resign(e), p.id, &FoundingPin::Unpinned), Err(RegistryError::BadFounding(_))));
        let mut e = good.clone();
        e.recovery_signature = None;
        assert!(matches!(RegistryState::from_founding(&resign(e), p.id, &FoundingPin::Unpinned), Err(RegistryError::BadFounding(_))));
        let mut e = good.clone();
        e.by = DeviceId::new();
        assert!(matches!(RegistryState::from_founding(&resign(e), p.id, &FoundingPin::Unpinned), Err(RegistryError::BadFounding(_))));
        let mut e = good.clone();
        e.prev_hash = [1; 32];
        assert_eq!(RegistryState::from_founding(&resign(e), p.id, &FoundingPin::Unpinned).unwrap_err(), RegistryError::BadPrevHash { seq: 0 });
        // Another founding entry by the same device and recovery key is still not the pinned one.
        let mut e = good;
        e.at += 1;
        assert_eq!(RegistryState::from_founding(&resign(e), p.id, &p.pin()).unwrap_err(), RegistryError::FoundingMismatch);
    }

    #[test]
    fn rollback_and_fork_are_detected() {
        let mut p = Practice::new();
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        let phone = p.add(&founder, Role::Member);
        let short = p.entries.clone();
        let revoke = Registry::revoke_device(&p.state, &founder, phone.device_id(), T).unwrap();
        p.push(revoke);
        let known = p.state.head();

        // Up to date and extended chains pass.
        assert!(Registry::verify(&p.entries, p.id, &p.pin(), Some(&known)).is_ok());
        let mut longer = Practice { entries: p.entries.clone(), state: p.state.clone(), id: p.id, rk: p.rk.clone(), founder: DeviceKeys::from_vault_bytes(&founder.to_vault_bytes()).unwrap() };
        longer.add(&founder, Role::Member);
        assert!(Registry::verify(&longer.entries, p.id, &p.pin(), Some(&known)).is_ok());

        // The server hides the revocation.
        assert_eq!(Registry::verify(&short, p.id, &p.pin(), Some(&known)).unwrap_err(), RegistryError::Rollback);
        // Or serves a fork of the same length made by a (later revoked) admin.
        let mut fork = Practice { entries: short.clone(), state: p.verify(&short).unwrap(), id: p.id, rk: p.rk.clone(), founder: DeviceKeys::from_vault_bytes(&founder.to_vault_bytes()).unwrap() };
        fork.add(&founder, Role::Member);
        assert_eq!(fork.entries.len(), p.entries.len());
        assert_eq!(Registry::verify(&fork.entries, p.id, &p.pin(), Some(&known)).unwrap_err(), RegistryError::Rollback);
        let json = serde_json::to_string(&known).unwrap();
        assert_eq!(serde_json::from_str::<RegistryHead>(&json).unwrap(), known);
    }

    #[test]
    fn epoch_seq_tracks_initial_and_rotation_entries() {
        let mut p = Practice::new();
        assert_eq!(p.state.epoch_seq(crate::FIRST_EPOCH), Some(0));
        assert_eq!(p.state.epoch_seq(2), None);
        let founder = DeviceKeys::from_vault_bytes(&p.founder.to_vault_bytes()).unwrap();
        let phone = p.add(&founder, Role::Member);
        let rev = Registry::revoke_and_rotate(&p.state, &founder, phone.device_id(), 0, 2, [1; 32], [2; 32], T).unwrap();
        p.push(rev);
        assert_eq!(p.state.epoch_seq(2), Some(2));
        let rot = Registry::rotate_key(&p.state, &founder, 3, [3; 32], [4; 32], T).unwrap();
        p.push(rot);
        assert_eq!(p.state.epoch_seq(3), Some(3));
        assert_eq!(p.state.epoch_seq(4), None);
    }
}
