//! Synthetic TUF repositories for update tests; seeds here are never release keys.
use std::{fs, path::PathBuf};

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn canonical(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    value
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes,
            olpc_cjson::CanonicalFormatter::new(),
        ))
        .unwrap();
    bytes
}

fn key(seed: u8) -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
}

fn public(seed: u8) -> Value {
    json!({"keytype":"ed25519", "scheme":"ed25519", "keyval":{
        "public":hex(key(seed).public_key().as_ref())
    }})
}

fn keyid(seed: u8) -> String {
    hex(&Sha256::digest(canonical(&public(seed))))
}

fn signed(value: Value, seeds: &[u8]) -> Vec<u8> {
    let message = canonical(&value);
    let signatures: Vec<Value> = seeds
        .iter()
        .map(|seed| json!({"keyid":keyid(*seed),"sig":hex(key(*seed).sign(&message).as_ref())}))
        .collect();
    serde_json::to_vec(&json!({"signed":value,"signatures":signatures})).unwrap()
}

fn description(bytes: &[u8], version: u64) -> Value {
    json!({"version":version,"length":bytes.len(),"hashes":{"sha256":hex(&Sha256::digest(bytes))}})
}

pub(super) struct RepositoryFixture {
    pub dir: TempDir,
    /// Initially provisioned root. Rotation never silently replaces this pin.
    pub root: Vec<u8>,
    pub version: u64,
    pub release: u64,
    pub abi: u64,
    pub expires: String,
    pub payload: Vec<u8>,
    pub rotated: bool,
    pub snapshot_only: bool,
    pub sign_with_revoked_key: bool,
    pub expired_role: Option<&'static str>,
    pub profile: &'static str,
}

impl RepositoryFixture {
    pub fn new() -> Self {
        let mut fixture = Self {
            dir: tempfile::tempdir().unwrap(),
            root: Vec::new(),
            version: 1,
            release: 1,
            abi: 1,
            expires: "2099-01-01T00:00:00Z".into(),
            payload: b"synthetic GenOS update image".to_vec(),
            rotated: false,
            snapshot_only: false,
            sign_with_revoked_key: false,
            expired_role: None,
            profile: "genos-x86_64-qemu-v1",
        };
        fs::create_dir(fixture.metadata()).unwrap();
        fs::create_dir(fixture.targets()).unwrap();
        fixture.root = fixture.root_metadata(1, 1, &[1]);
        fs::write(fixture.metadata().join("1.root.json"), &fixture.root).unwrap();
        fixture.publish();
        fixture
    }

    pub fn metadata(&self) -> PathBuf {
        self.dir.path().join("metadata")
    }

    pub fn targets(&self) -> PathBuf {
        self.dir.path().join("targets")
    }

    fn expiration(&self, role: &str) -> &str {
        if self.expired_role == Some(role) {
            "2000-01-01T00:00:00Z"
        } else {
            &self.expires
        }
    }

    fn root_metadata(&self, version: u64, seed: u8, signers: &[u8]) -> Vec<u8> {
        let id = keyid(seed);
        let mut keys = serde_json::Map::new();
        keys.insert(id.clone(), public(seed));
        let role = json!({"keyids":[id],"threshold":1});
        let snapshot = if self.snapshot_only && version > 1 {
            keys.insert(keyid(2), public(2));
            json!({"keyids":[keyid(2)],"threshold":1})
        } else {
            role.clone()
        };
        signed(
            json!({
                "_type":"root","spec_version":"1.0.0","version":version,
                "expires":self.expiration("root"),"consistent_snapshot":false,"keys":keys,
                "roles":{"root":role,"timestamp":role,"snapshot":snapshot,"targets":role}
            }),
            signers,
        )
    }

    pub fn root_at(&self, version: u64) -> Vec<u8> {
        self.root_metadata(version, 1, &[1])
    }

    pub fn rotated_root_at(&self, version: u64) -> Vec<u8> {
        self.root_metadata(version, 2, &[2])
    }

    pub fn restored_root_at(&self, version: u64) -> Vec<u8> {
        self.root_metadata(version, 1, &[1, 2])
    }

    /// Each top-level role requires two distinct keys from the supplied set.
    pub fn threshold_root(&self, version: u64, seeds: [u8; 3], signers: &[u8]) -> Vec<u8> {
        let keys: serde_json::Map<String, Value> = seeds
            .iter()
            .map(|seed| (keyid(*seed), public(*seed)))
            .collect();
        let ids: Vec<String> = seeds.iter().map(|seed| keyid(*seed)).collect();
        let role = json!({"keyids":ids,"threshold":2});
        signed(
            json!({
                "_type":"root","spec_version":"1.0.0","version":version,
                "expires":self.expiration("root"),"consistent_snapshot":false,"keys":keys,
                "roles":{"root":role,"timestamp":role,"snapshot":role,"targets":role}
            }),
            signers,
        )
    }

    /// Re-sign bottom-up so a denied role is reached through valid parent hashes.
    /// Signers are supplied in targets, snapshot, timestamp order.
    pub fn publish_threshold(&self, signers: [&[u8]; 3]) {
        self.publish();
        let mut previous: Option<(&str, Vec<u8>)> = None;
        for (index, name) in ["targets.json", "snapshot.json", "timestamp.json"]
            .into_iter()
            .enumerate()
        {
            let path = self.metadata().join(name);
            let mut document: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            if let Some((previous_name, bytes)) = previous {
                document["signed"]["meta"][previous_name] = description(&bytes, self.version);
            }
            let bytes = signed(document["signed"].clone(), signers[index]);
            fs::write(path, &bytes).unwrap();
            previous = Some((name, bytes));
        }
    }

    pub fn root_chain(&self, last: u64) {
        for version in 2..=last {
            fs::write(
                self.metadata().join(format!("{version}.root.json")),
                self.root_at(version),
            )
            .unwrap();
        }
    }

    /// Root 2 removes key 1 from all roles and is authorized by both root sets.
    pub fn rotate(&mut self) {
        fs::write(
            self.metadata().join("2.root.json"),
            self.root_metadata(2, 2, &[1, 2]),
        )
        .unwrap();
        self.rotated = true;
        self.publish();
    }

    pub fn rotate_snapshot(&mut self) {
        self.snapshot_only = true;
        fs::write(
            self.metadata().join("2.root.json"),
            self.root_metadata(2, 1, &[1]),
        )
        .unwrap();
        self.publish();
    }

    /// Publish a coherent metadata chain after changing versions, expiry or bytes.
    pub fn publish(&self) {
        let seed = if self.rotated && !self.sign_with_revoked_key {
            2
        } else {
            1
        };
        fs::write(self.targets().join("genos.img"), &self.payload).unwrap();
        let targets = signed(
            json!({
                "_type":"targets","spec_version":"1.0.0","version":self.version,
                "expires":self.expiration("targets"),"targets":{"genos.img":{
                    "length":self.payload.len(),"hashes":{"sha256":hex(&Sha256::digest(&self.payload))},
                    "custom":{"release":self.release,"abi":self.abi,"profile":self.profile}
                }}
            }),
            &[seed],
        );
        let snapshot = signed(
            json!({
                "_type":"snapshot","spec_version":"1.0.0","version":self.version,
                "expires":self.expiration("snapshot"),"meta":{"targets.json":description(&targets,self.version)}
            }),
            &[if self.snapshot_only { 2 } else { seed }],
        );
        let timestamp = signed(
            json!({
                "_type":"timestamp","spec_version":"1.0.0","version":self.version,
                "expires":self.expiration("timestamp"),"meta":{"snapshot.json":description(&snapshot,self.version)}
            }),
            &[seed],
        );
        for (name, bytes) in [
            ("targets.json", targets),
            ("snapshot.json", snapshot),
            ("timestamp.json", timestamp),
        ] {
            fs::write(self.metadata().join(name), bytes).unwrap();
        }
    }
}
