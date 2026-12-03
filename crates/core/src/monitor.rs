//! Monitor geometry and identity.

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub id: String,
    pub connector: String,
    pub rect: Rect,
    pub primary: bool,
}

/// Ids for `(connector, edid)` pairs, in the same order.
pub fn assign_ids(raw: &[(String, Option<Vec<u8>>)]) -> Vec<String> {
    let hashes: Vec<Option<String>> = raw
        .iter()
        .map(|(_, edid)| edid.as_deref().filter(|e| !e.is_empty()).map(hash))
        .collect();
    raw.iter()
        .zip(&hashes)
        .map(|((connector, _), own)| match own {
            None => format!("connector:{connector}"),
            // shortcut: a twin left alone loses its suffix and so its entry;
            // match on the prefix if twin setups need to survive unplugging.
            Some(h) if hashes.iter().filter(|o| *o == own).count() > 1 => {
                format!("edid:{h}:{connector}")
            }
            Some(h) => format!("edid:{h}"),
        })
        .collect()
}

fn hash(edid: &[u8]) -> String {
    Sha256::digest(edid)[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(connector: &str, edid: Option<&[u8]>) -> (String, Option<Vec<u8>>) {
        (connector.into(), edid.map(<[u8]>::to_vec))
    }

    #[test]
    fn id_is_edid_hash() {
        let a = assign_ids(&[raw("DP-0", Some(b"one"))]);
        let moved = assign_ids(&[raw("HDMI-0", Some(b"one"))]);
        assert!(a[0].starts_with("edid:"));
        assert_eq!(a, moved);
        assert_ne!(a, assign_ids(&[raw("DP-0", Some(b"two"))]));
    }

    #[test]
    fn id_falls_back_to_connector() {
        let ids = assign_ids(&[raw("DP-0", None), raw("DP-1", Some(b""))]);
        assert_eq!(ids, ["connector:DP-0", "connector:DP-1"]);
    }

    #[test]
    fn twin_edids_get_distinct_ids() {
        let ab = assign_ids(&[raw("DP-0", Some(b"twin")), raw("DP-1", Some(b"twin"))]);
        let ba = assign_ids(&[raw("DP-1", Some(b"twin")), raw("DP-0", Some(b"twin"))]);
        assert_ne!(ab[0], ab[1]);
        assert_eq!(ab[0], ba[1]);
        assert_eq!(ab[1], ba[0]);
    }
}
