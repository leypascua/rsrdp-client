use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
pub struct KnownHostsStore {
    hosts: BTreeMap<String, String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Trust {
    Unknown,
    Match,
    Changed,
}

pub fn fingerprint(der: &[u8]) -> String {
    format!("{:x}", Sha256::digest(der))
}

impl KnownHostsStore {
    pub fn evaluate(&self, endpoint: &str, der: &[u8]) -> Trust {
        match self.hosts.get(endpoint) {
            None => Trust::Unknown,
            Some(saved) if saved == &fingerprint(der) => Trust::Match,
            Some(_) => Trust::Changed,
        }
    }
    pub fn trust(&mut self, endpoint: &str, der: &[u8]) {
        self.hosts.insert(endpoint.into(), fingerprint(der));
    }
    pub fn encode(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }
}

#[test]
fn changed_certificate_requires_decision() {
    let mut hosts = KnownHostsStore::default();
    let host = "example:3389";
    assert_eq!(hosts.evaluate(host, b"a"), Trust::Unknown);
    hosts.trust(host, b"a");
    assert_eq!(hosts.evaluate(host, b"a"), Trust::Match);
    assert_eq!(hosts.evaluate(host, b"b"), Trust::Changed);
}
