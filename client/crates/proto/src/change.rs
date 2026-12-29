//! Changes (one record mutation each) and the batches they travel in.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{DeviceId, Error, Hlc, RecordId};

/// Most changes in one batch.
pub const MAX_BATCH_CHANGES: usize = 256;
/// Largest serialized (CBOR, before compression) batch in bytes.
pub const MAX_BATCH_BYTES: usize = 1024 * 1024;
/// CBOR bytes around the list of changes (map header, keys, array header, snapshot flag), rounded up.
const BATCH_OVERHEAD: usize = 32;

/// What a change does to its record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    /// Create the record or set the given fields.
    Upsert,
    /// Delete the record (tombstone); `fields` is empty, or only a mark such as `destroyed`.
    Delete,
}

/// One record mutation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Record type, e.g. `"client"`, `"invoice"`.
    pub record_type: String,
    /// The record.
    pub record_id: RecordId,
    /// Upsert or delete.
    pub op: Op,
    /// The fields set by this change (not the whole record). Any JSON value; values come back
    /// exactly as sent (null, booleans, integers, floats, strings, nested arrays and objects).
    pub fields: BTreeMap<String, Value>,
    /// When the change was made (last writer wins per field by this).
    pub hlc: Hlc,
    /// Schema version of the app that made it ([`crate::SCHEMA_VERSION`]).
    pub schema: u32,
}

impl Change {
    /// Size of this change in a serialized batch, in bytes.
    pub fn encoded_len(&self) -> usize {
        to_cbor(self).len()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The plaintext of one [`crate::Envelope`]: up to [`MAX_BATCH_CHANGES`] changes and
/// [`MAX_BATCH_BYTES`] bytes. [`crate::envelope::seal`] refuses a batch over the limits; use
/// [`split_into_batches`] to stay inside them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangeBatch {
    /// The changes, in the order they were made.
    pub changes: Vec<Change>,
    /// Highest `device_seq` the sender had seen from each device when sealing this batch (since 0.4).
    /// Lets receivers detect a server that withholds or forks another device's history (design §13).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<DeviceId, u64>,
    /// `true` for envelopes produced by server-side compaction (`POST /v1/compact`, GDPR Art. 17).
    #[serde(default, skip_serializing_if = "is_false")]
    pub snapshot: bool,
}

impl ChangeBatch {
    /// CBOR form, checked against both limits ([`Error::TooLarge`]).
    pub(crate) fn to_cbor(&self) -> Result<Vec<u8>, Error> {
        if self.changes.len() > MAX_BATCH_CHANGES {
            return Err(Error::TooLarge);
        }
        let bytes = to_cbor(self);
        if bytes.len() > MAX_BATCH_BYTES {
            return Err(Error::TooLarge);
        }
        Ok(bytes)
    }

    /// From CBOR, checked against both limits.
    pub(crate) fn from_cbor(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_BATCH_BYTES {
            return Err(Error::TooLarge);
        }
        let batch: ChangeBatch =
            ciborium::from_reader(bytes).map_err(|_| Error::Malformed("change batch"))?;
        if batch.changes.len() > MAX_BATCH_CHANGES {
            return Err(Error::TooLarge);
        }
        Ok(batch)
    }
}

fn to_cbor<T: Serialize>(value: &T) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(value, &mut out).expect("serializing to memory cannot fail");
    out
}

/// Additional CBOR bytes added to a [`ChangeBatch`] by attaching `seen`.
pub fn seen_overhead(seen: &BTreeMap<DeviceId, u64>) -> usize {
    if seen.is_empty() {
        return 0;
    }
    // 5 bytes for CBOR key "seen" + serialized map bytes.
    5 + to_cbor(seen).len()
}

/// Splits changes into batches that respect both limits, reserving `extra_overhead` bytes per batch
/// (e.g. from [`seen_overhead`]) so attaching extra metadata cannot push a batch over [`MAX_BATCH_BYTES`].
/// [`Error::TooLarge`] if a single change plus overhead is bigger than a batch may be (put big content into a
/// blob instead).
pub fn split_into_batches_with_overhead(
    changes: Vec<Change>,
    extra_overhead: usize,
) -> Result<Vec<ChangeBatch>, Error> {
    let base = BATCH_OVERHEAD.saturating_add(extra_overhead);
    if base > MAX_BATCH_BYTES {
        return Err(Error::TooLarge);
    }
    let mut batches = Vec::new();
    let mut current = Vec::new();
    let mut size = base;
    for change in changes {
        let len = change.encoded_len();
        if base.saturating_add(len) > MAX_BATCH_BYTES {
            return Err(Error::TooLarge);
        }
        if current.len() == MAX_BATCH_CHANGES || size.saturating_add(len) > MAX_BATCH_BYTES {
            batches.push(ChangeBatch { changes: std::mem::take(&mut current), seen: BTreeMap::new(), snapshot: false });
            size = base;
        }
        size += len;
        current.push(change);
    }
    if !current.is_empty() {
        batches.push(ChangeBatch { changes: current, seen: BTreeMap::new(), snapshot: false });
    }
    Ok(batches)
}

/// Splits changes into batches that respect both limits, keeping their order.
/// [`Error::TooLarge`] if a single change is bigger than a batch may be (put big content into a
/// blob instead).
pub fn split_into_batches(changes: Vec<Change>) -> Result<Vec<ChangeBatch>, Error> {
    split_into_batches_with_overhead(changes, 0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{DeviceId, SCHEMA_VERSION};
    use serde_json::json;

    pub(crate) fn sample_change(n: u64, payload: &str) -> Change {
        Change {
            record_type: "client".into(),
            record_id: RecordId::new(),
            op: Op::Upsert,
            fields: BTreeMap::from([
                ("name".to_string(), json!(payload)),
                ("n".to_string(), json!(n)),
            ]),
            hlc: Hlc { wall_ms: 1_700_000_000_000 + n, counter: 0, device_id: DeviceId::from_bytes([9; 16]) },
            schema: SCHEMA_VERSION,
        }
    }

    #[test]
    fn json_values_round_trip_exactly_through_cbor() {
        let fields: BTreeMap<String, Value> = serde_json::from_value(json!({
            "null": null,
            "t": true,
            "f": false,
            "zero": 0,
            "neg": -1,
            "i64_min": i64::MIN,
            "i64_max": i64::MAX,
            "u64_max": u64::MAX,
            "cents": 12050,
            "float": 0.1,
            "float_int": 3.0,
            "big_float": 1.0e300,
            "neg_float": -2.5,
            "empty": "",
            "text": "Grüße, 患者 \u{1F600} \"quoted\" \\ \n",
            "list": [1, "two", null, [3, [4]], {"k": false}],
            "obj": {"a": {"b": {"c": [1, 2, {"d": null}]}}, "": 1},
            "empty_list": [],
            "empty_obj": {}
        }))
        .unwrap();
        let mut change = sample_change(1, "x");
        change.fields = fields;
        let delete = Change { op: Op::Delete, fields: BTreeMap::new(), ..sample_change(2, "") };
        let batch = ChangeBatch { changes: vec![change, delete], seen: BTreeMap::new(), snapshot: false };
        let back = ChangeBatch::from_cbor(&batch.to_cbor().unwrap()).unwrap();
        assert_eq!(back, batch);
        // Integer-valued floats stay floats, integers stay integers.
        let f = &back.changes[0].fields;
        assert!(f["float_int"].is_f64() && f["cents"].is_u64() && f["neg"].is_i64());
        assert_eq!(serde_json::to_string(&back).unwrap(), serde_json::to_string(&batch).unwrap());
        // And the JSON form (used by the core's DB) round-trips too.
        let json = serde_json::to_string(&batch).unwrap();
        assert_eq!(serde_json::from_str::<ChangeBatch>(&json).unwrap(), batch);
        assert!(json.contains("\"op\":\"upsert\"") && json.contains("\"op\":\"delete\""));
    }

    #[test]
    fn splitting_respects_the_count_limit() {
        let changes: Vec<Change> = (0..1000).map(|n| sample_change(n, "a")).collect();
        let batches = split_into_batches(changes.clone()).unwrap();
        assert_eq!(batches.iter().map(|b| b.changes.len()).collect::<Vec<_>>(), vec![256, 256, 256, 232]);
        let flat: Vec<Change> = batches.into_iter().flat_map(|b| b.changes).collect();
        assert_eq!(flat, changes, "order and content are kept");
        assert!(split_into_batches(Vec::new()).unwrap().is_empty());
    }

    #[test]
    fn splitting_respects_the_size_limit() {
        let big = "x".repeat(300 * 1024);
        let changes: Vec<Change> = (0..10).map(|n| sample_change(n, &big)).collect();
        let batches = split_into_batches(changes).unwrap();
        assert_eq!(batches.iter().map(|b| b.changes.len()).collect::<Vec<_>>(), vec![3, 3, 3, 1]);
        for b in &batches {
            let len = b.to_cbor().unwrap().len();
            assert!(len <= MAX_BATCH_BYTES);
            let sum: usize = b.changes.iter().map(Change::encoded_len).sum();
            assert!(len <= sum + BATCH_OVERHEAD, "the size estimate is an upper bound");
        }
        // A mix: small ones fill up the rest of a batch.
        let mut mixed: Vec<Change> = (0..300).map(|n| sample_change(n, "small")).collect();
        mixed.insert(100, sample_change(1000, &"y".repeat(1000 * 1024)));
        let batches = split_into_batches(mixed).unwrap();
        assert!(batches.iter().all(|b| b.changes.len() <= MAX_BATCH_CHANGES && b.to_cbor().is_ok()));
        assert_eq!(batches.iter().map(|b| b.changes.len()).sum::<usize>(), 301);
    }

    #[test]
    fn oversized_change_and_batch_are_refused() {
        let huge = sample_change(1, &"z".repeat(MAX_BATCH_BYTES));
        assert_eq!(split_into_batches(vec![huge.clone()]).unwrap_err(), Error::TooLarge);
        assert_eq!(ChangeBatch { changes: vec![huge], seen: BTreeMap::new(), snapshot: false }.to_cbor().unwrap_err(), Error::TooLarge);
        let many = ChangeBatch { changes: (0..257).map(|n| sample_change(n, "a")).collect(), seen: BTreeMap::new(), snapshot: false };
        assert_eq!(many.to_cbor().unwrap_err(), Error::TooLarge);
        // Just under the limit works.
        let fits = sample_change(1, &"z".repeat(MAX_BATCH_BYTES - 1024));
        assert_eq!(split_into_batches(vec![fits]).unwrap().len(), 1);
        assert!(matches!(ChangeBatch::from_cbor(b"\xff\x00garbage"), Err(Error::Malformed(_))));
    }

    #[test]
    fn splitting_with_seen_overhead_never_exceeds_max_batch_bytes() {
        let mut seen = BTreeMap::new();
        for i in 0..50u8 {
            seen.insert(DeviceId::from_bytes([i; 16]), 1_000_000 + u64::from(i));
        }
        let overhead = seen_overhead(&seen);
        assert!(overhead > 1000);
        let changes: Vec<Change> = (0..6).map(|n| sample_change(n, &"x".repeat(340 * 1024))).collect();
        let batches = split_into_batches_with_overhead(changes, overhead).unwrap();
        assert!(batches.len() >= 2);
        for mut b in batches {
            b.seen = seen.clone();
            let len = b.to_cbor().unwrap().len();
            assert!(len <= MAX_BATCH_BYTES, "batch exceeded limit: {len}");
        }
    }
}
