//! Per-session "zählt als Sitzung" / "zählt als Behandlung" (Stefan 2026-12-08, 0.2.2): prefilled from the
//! kind, stored on the session; sessions without own values follow their kind as before. Made-up data only.

mod common;

use common::{assert_shape, Device};
use serde_json::{json, Value};

fn counts(d: &Device, client: &str) -> (u64, u64) {
    let c = d.call("get", json!({"type": "client", "id": client}));
    (c["session_count"].as_u64().unwrap(), c["sitting_count"].as_u64().unwrap())
}

#[test]
fn sessions_carry_their_own_counting_flags() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let kinds = d.list("session_kind");
    let therapy = kinds.iter().find(|k| k["counts"] == json!(true) && k["counts_session"] == json!(true)).unwrap();
    let therapy = therapy["id"].as_str().unwrap();
    let nina = d.client("Nina", "Muster", json!({"started_on": ""}));

    // Older session (no own values): reads the kind's flags.
    let old = d.save("session", None, json!({"client_id": nina, "date": "2026-11-02", "kind_id": therapy}));
    assert_shape("Session", &old);
    assert_eq!((old["counts"].clone(), old["counts_session"].clone()), (json!(true), json!(true)));
    assert_eq!(counts(&d, &nina), (1, 1));

    // Own values win over the kind.
    let own = d.save("session", None, json!({"client_id": nina, "date": "2026-11-03", "kind_id": therapy, "counts": false, "counts_session": false}));
    assert_eq!((own["counts"].clone(), own["counts_session"].clone()), (json!(false), json!(false)));
    assert_eq!(counts(&d, &nina), (1, 1), "the second session counts neither way");
    let c = d.call("get", json!({"type": "client", "id": nina}));
    assert_eq!(c["start"], "2026-11-02");

    // Only treatment off: still a sitting.
    let id = own["id"].as_str().unwrap();
    d.save("session", Some(id), json!({"counts_session": true}));
    assert_eq!(counts(&d, &nina), (1, 2));

    // Changing the kind moves only sessions without own values.
    d.save("session_kind", Some(therapy), json!({"counts": false, "counts_session": false}));
    assert_eq!(counts(&d, &nina), (0, 1), "old session follows the kind; the own one keeps its sitting");
    let old_again = d.call("get", json!({"type": "session", "id": old["id"]}));
    assert_eq!(old_again["counts"], json!(false));

    // null = follow the kind again; a non-boolean is refused.
    d.save("session", Some(id), json!({"counts": null, "counts_session": null}));
    assert_eq!(counts(&d, &nina), (0, 0));
    assert_eq!(d.code("save", json!({"type": "session", "id": id, "fields": {"counts": "ja"}})), "invalid");

    // A session without a kind counts both ways unless it says otherwise.
    d.save("session", None, json!({"client_id": nina, "date": "2026-11-04"}));
    d.save("session", None, json!({"client_id": nina, "date": "2026-11-05", "counts": false}));
    assert_eq!(counts(&d, &nina), (1, 2));
    let first: Vec<Value> = d.list("session");
    assert!(first.iter().all(|s| s["counts"].is_boolean() && s["counts_session"].is_boolean()));
}
