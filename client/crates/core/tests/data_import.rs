//! Data import through `dispatch`: preview checks every row and writes nothing; every row that can become a
//! record comes in, values that don't fit are left out.
//! All names and data are made up.

mod common;

use common::{assert_shape, Device};
use serde_json::{json, Value};

fn errors(preview: &Value) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for row in preview["rows"].as_array().unwrap() {
        for e in row["errors"].as_array().unwrap() {
            out.push((row["line"].as_u64().unwrap(), e.as_str().unwrap().to_string()));
        }
    }
    out
}

#[test]
fn clients_then_sessions_keep_rows_drop_bad_values() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.client("Ada", "Vorlage", json!({"email": "ada.vorlage@example.at"}));
    let pending = d.call("sync_status", json!({}))["pending"].clone();

    // ---- clients, pasted from Excel (tabs) ----
    let text = "Nachname\tVorname\tE-Mail\tGeburtsdatum\tHonorar\tAnrede\tBeginn\tSpalte X\n\
                Muster\tNina\tnina.muster@example.at\t5.3.83\t95,50\tFrau\t01.02.2025\tegal\n\
                Beispiel\tPaul\tpaul@example\t\t\tHerr\t\t\n\
                Vorlage\tAda\t\t\t\t\t\t\n\
                Probe\tKim\t\t31.02.1990\t\tdivers\t\t\n";
    let preview = d.call("import_preview", json!({"kind": "clients", "text": text}));
    assert_shape("ImportPreview", &preview);
    assert_shape("ImportRow", &preview["rows"][0]);
    assert_shape("ImportField", &preview["fields"][0]);
    assert_eq!(preview["mapping"], json!(["last_name", "first_name", "email", "birth_date", "fee", "gender", "started_on", null]));
    assert_eq!((preview["ok"].clone(), preview["failed"].clone()), (json!(3), json!(1)), "only the existing client is skipped");
    assert_eq!(preview["rows"][0]["values"]["birth_date"], "1983-03-05");
    assert_eq!(preview["rows"][0]["values"]["fee"], "95.50");
    let errs = errors(&preview);
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].0 == 4 && errs[0].1.contains("gibt es schon"), "{errs:?}");
    let warns = |row: usize| preview["rows"][row]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(warns(1).iter().any(|w| w.contains("keine E-Mail-Adresse") && w.contains("weggelassen")), "{:?}", warns(1));
    assert!(!warns(1).iter().any(|w| w.contains("Beginn")), "no start: stays empty, no warning");
    assert!(warns(3).iter().any(|w| w.contains("kein Datum")), "{:?}", warns(3));
    assert_eq!(preview["rows"][1]["fields"], json!(["email"]), "columns with a hint");
    assert_eq!(preview["rows"][0]["fields"], json!([]));
    assert_eq!(d.list("client").len(), 1, "the preview writes nothing");
    assert_eq!(d.call("sync_status", json!({}))["pending"], pending, "nor queues anything for sync");

    // One column left out by hand; the bad values are dropped, the existing client skipped, the rest comes in.
    let mapping = json!(["last_name", "first_name", "email", "birth_date", null, "gender", "started_on", null]);
    let result = d.call("import_run", json!({"kind": "clients", "text": text, "mapping": mapping}));
    assert_shape("ImportResult", &result);
    assert_eq!((result["created"].clone(), result["skipped"].clone()), (json!(3), json!(1)));
    let clients = d.list("client");
    assert_eq!(clients.len(), 4);
    let nina = clients.iter().find(|c| c["last_name"] == "Muster").unwrap();
    assert_eq!((nina["birth_date"].clone(), nina["fee"].clone(), nina["gender"].clone()), (json!("1983-03-05"), Value::Null, json!("F")), "fee column was left out");
    assert!(!nina["invoice_password"].as_str().unwrap().is_empty(), "a new client gets an invoice password like in the form");
    let paul = clients.iter().find(|c| c["last_name"] == "Beispiel").unwrap();
    assert_eq!(paul["email"], "", "the bad e-mail address was left out");
    let kim = clients.iter().find(|c| c["last_name"] == "Probe").unwrap();
    assert_eq!((kim["birth_date"].clone(), kim["gender"].clone()), (Value::Null, json!("N")));
    assert_eq!((kim["started_on"].clone(), kim["start"].clone(), kim["kuerzel"].clone()), (json!(""), Value::Null, json!("KiPr")), "no start; Kürzel from the name");
    assert_eq!(nina["start"], "2025-02-01");
    assert_ne!(d.call("sync_status", json!({}))["pending"], pending, "the import goes out through sync");

    // ---- sessions, CSV with ; and quotes; matched by Kürzel; notes go into the session fields ----
    let fields = d.list("session_field");
    let (first, second) = (fields[0]["label"].as_str().unwrap(), fields[1]["label"].as_str().unwrap());
    let csv = format!(
        "Kürzel;Datum;Dauer;Sitzungsart;Notiz;{second}\n\
         NiMu;03.02.2025;50;Erstgespräch;\"Erstes Gespräch; Anliegen\nzweite Zeile\";ruhig\n\
         pabe;10.02.2025;;;kurz;\n\
         PaBe;2025-02-17;0;;;\n\
         NiUn;17.02.2025;50;;;\n\
         NiMu;24.02.2025;50;Yoga;;\n"
    );
    let preview = d.call("import_preview", json!({"kind": "sessions", "text": csv}));
    let ids: Vec<String> = fields.iter().map(|f| format!("field:{}", f["id"].as_str().unwrap())).collect();
    assert_eq!(preview["mapping"], json!(["client", "date", "minutes", "kind", ids[0], ids[1]]), "notes map to the first field ({first})");
    assert_eq!(preview["rows"][0]["values"]["client"], "Nina Muster");
    let errs = errors(&preview);
    assert_eq!((preview["ok"].clone(), preview["failed"].clone()), (json!(4), json!(1)), "{errs:?}");
    assert!(errs.iter().any(|(l, e)| *l == 6 && e.contains("nicht gefunden")), "{errs:?}");
    let warn_text = |row: usize| preview["rows"][row]["warnings"].to_string();
    assert!(warn_text(2).contains("Dauer") && warn_text(2).contains("weggelassen"), "Dauer 0 refused by the form: saved without it: {}", warn_text(2));
    assert_eq!(preview["rows"][2]["fields"], json!(["minutes"]), "only the refused column is flagged");
    assert!(warn_text(4).contains("Yoga"), "{}", warn_text(4));
    assert_eq!(preview["rows"][4]["fields"], json!(["kind"]));
    assert!(d.list("session").is_empty());

    assert_eq!(d.call("import_run", json!({"kind": "sessions", "text": csv}))["created"], 4);
    let sessions = d.list("session");
    assert_eq!(sessions.len(), 4);
    let s = sessions.iter().find(|s| s["date"] == "2025-02-03").unwrap();
    assert_eq!(s["texts"][0], json!({"label": first, "text": "Erstes Gespräch; Anliegen\nzweite Zeile"}));
    assert_eq!(s["texts"][1], json!({"label": second, "text": "ruhig"}));
    assert_eq!(s["minutes"], 50);
    let kind = d.list("session_kind").into_iter().find(|k| k["name"] == "Erstgespräch").unwrap();
    assert_eq!(s["kind_id"], kind["id"]);
    let yoga = sessions.iter().find(|s| s["date"] == "2025-02-24").unwrap();
    assert_eq!(yoga["kind_id"], Value::Null, "unknown session kind left out");
    // Start = the earlier of the imported start and the first counting session (the Erstgespräch does not count).
    let start = |last: &str| d.list("client").into_iter().find(|c| c["last_name"] == last).unwrap()["start"].clone();
    assert_eq!(start("Muster"), "2025-02-01", "imported start is earlier than the first session");
    assert_eq!(start("Beispiel"), "2025-02-10", "no start typed: the first session");

    // Name or e-mail can be chosen instead of the Kürzel.
    let by_mail = d.call("import_preview", json!({"kind": "sessions", "match_by": "email", "text": "E-Mail;Datum\nnina.muster@example.at;01.03.2025\n"}));
    assert_eq!((by_mail["mapping"].clone(), by_mail["ok"].clone()), (json!(["client", "date"]), json!(1)));
    let by_name = d.call("import_preview", json!({"kind": "sessions", "match_by": "name", "text": "Name;Datum\nBeispiel Paul;01.03.2025\nPaul Beispiel;02.03.2025\n"}));
    assert_eq!(by_name["ok"], 2);

    // Ambiguous codes and names are refused (and the records say so); whole-table problems come without rows.
    d.client("Nina", "Muster", json!({}));
    let p = d.call("import_preview", json!({"kind": "sessions", "text": "Klient;Datum\nNiMu;01.03.2025\n"}));
    assert!(errors(&p)[0].1.contains("mehrere"), "{:?}", errors(&p));
    assert!(d.list("client").iter().filter(|c| c["kuerzel"] == "NiMu").all(|c| c["kuerzel_duplicate"] == true));
    let p = d.call("import_preview", json!({"kind": "sessions", "match_by": "name", "text": "Klient;Datum\nMuster Nina;01.03.2025\n"}));
    assert!(errors(&p)[0].1.contains("mehrdeutig"));
    let p = d.call("import_preview", json!({"kind": "sessions", "text": "Notiz;Datum\nx;01.03.2025\n"}));
    assert!(p["problems"][0].as_str().unwrap().starts_with("Pflichtspalte fehlt"));
    let p = d.call("import_preview", json!({"kind": "clients", "text": "Nachname;Vorname\n"}));
    assert!(p["problems"][0].as_str().unwrap().starts_with("Keine Daten"));
    assert_eq!(d.code("import_preview", json!({"kind": "rechnungen", "text": "a\nb"})), "invalid");
    assert_eq!(d.code("import_run", json!({"kind": "sessions", "text": "Klient;Datum\nNiemand;01.03.2025\n"})), "invalid", "nothing to take over");
    d.call("lock", json!({}));
    assert_eq!(d.code("import_preview", json!({"kind": "clients", "text": "Nachname;Vorname\nA;B\n"})), "locked");
}

#[test]
fn overwrite_adds_columns_after_a_partial_import() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.call("import_run", json!({"kind": "clients", "text": "Nachname;Vorname;E-Mail\nMuster;Nina;nina@example.at\nBeispiel;Paul;\n"}));
    let fields = d.list("session_field");
    let (first, second) = (fields[0]["label"].as_str().unwrap().to_string(), fields[1]["label"].as_str().unwrap().to_string());
    d.call("import_run", json!({"kind": "sessions", "text": format!("Kürzel;Datum;{first}\nNiMu;03.02.2025;alt\n")}));

    // Without overwrite: both are skipped as "already there".
    let text = "Nachname;Vorname;Telefon;E-Mail;Diagnose\nMuster;Nina;0664 123;;F32.1\nBeispiel;Paul;0664 456;;Quatsch\nNeu;Nora;;;\n";
    let p = d.call("import_preview", json!({"kind": "clients", "text": text}));
    assert_eq!((p["ok"].clone(), p["failed"].clone(), p["updated"].clone()), (json!(1), json!(2), json!(0)));
    assert_eq!(p["rows"][1]["fields"], json!(["diagnosis", "last_name"]), "a bad ICD code flags only its column");

    // With overwrite: filled cells replace, empty cells keep what is stored; a bad value is left out.
    let p = d.call("import_preview", json!({"kind": "clients", "text": text, "overwrite": true}));
    assert_shape("ImportPreview", &p);
    assert_shape("ImportRow", &p["rows"][0]);
    assert_eq!((p["ok"].clone(), p["failed"].clone(), p["updated"].clone()), (json!(3), json!(0), json!(2)));
    assert_eq!((p["rows"][0]["update"].clone(), p["rows"][2]["update"].clone()), (json!(true), json!(false)));
    let r = d.call("import_run", json!({"kind": "clients", "text": text, "overwrite": true}));
    assert_shape("ImportResult", &r);
    assert_eq!((r["created"].clone(), r["updated"].clone()), (json!(1), json!(2)));
    let clients = d.list("client");
    assert_eq!(clients.len(), 3);
    let nina = clients.iter().find(|c| c["last_name"] == "Muster").unwrap();
    assert_eq!((nina["phone"].clone(), nina["email"].clone(), nina["diagnosis"].clone()), (json!("0664 123"), json!("nina@example.at"), json!("F32.1")));
    let paul = clients.iter().find(|c| c["last_name"] == "Beispiel").unwrap();
    assert_eq!((paul["phone"].clone(), paul["diagnosis"].clone()), (json!("0664 456"), json!("")));

    // Sessions: same client, same day = the same session; a new column fills its field, the old text stays.
    let text = format!("Kürzel;Datum;Dauer;{second}\nNiMu;03.02.2025;50;neu\nNiMu;03.02.2025;45;doppelt\n");
    let p = d.call("import_preview", json!({"kind": "sessions", "text": text}));
    assert!(errors(&p).iter().all(|(_, e)| e.contains("schon eine Sitzung")), "{:?}", errors(&p));
    let r = d.call("import_run", json!({"kind": "sessions", "text": text, "overwrite": true}));
    assert_eq!((r["created"].clone(), r["updated"].clone(), r["skipped"].clone()), (json!(0), json!(1), json!(1)), "the second row may not overwrite the first");
    let sessions = d.list("session");
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["minutes"], 50);
    assert_eq!(sessions[0]["texts"][0]["text"], "alt");
    assert_eq!(sessions[0]["texts"][1]["text"], "neu");

    // Imported invoices are overwritten (Stefan 2026-12-07); ones finalised in the app never.
    let inv = "Kürzel;Rechnungsnummer;Rechnungsdatum;Betrag;Bezahlt am\nNiMu;7;03.02.2025;90;05.02.2025\n";
    d.call("import_run", json!({"kind": "invoices", "text": inv}));
    let p = d.call("import_preview", json!({"kind": "invoices", "text": inv}));
    assert!(errors(&p)[0].1.contains("gibt es schon"), "{:?}", errors(&p));
    let again = "Kürzel;Rechnungsnummer;Rechnungsdatum;Betrag\nNiMu;7;03.02.2025;120\n";
    let p = d.call("import_preview", json!({"kind": "invoices", "text": again, "overwrite": true}));
    assert!(errors(&p).is_empty(), "{:?}", p["rows"]);
    let r = d.call("import_run", json!({"kind": "invoices", "text": again, "overwrite": true}));
    assert_eq!((r["created"].clone(), r["updated"].clone()), (json!(0), json!(1)), "{r}");
    let invoices = d.list("invoice");
    assert_eq!(invoices.len(), 1);
    let i = &invoices[0];
    assert_eq!((i["number"].clone(), i["amount"].clone(), i["date"].clone()), (json!(7), json!("120.00"), json!("2025-02-03")));
    assert_eq!((i["locked"].clone(), i["paid_on"].clone()), (json!(true), json!("2025-02-05")), "what the row leaves out stays");

    let nina_id = nina["id"].as_str().unwrap();
    let draft = d.call("save", json!({"type": "invoice", "fields": {"client_id": nina_id, "date": "2026-01-10", "amount": "90.00"}}));
    let fin = d.call("invoice_finalize", json!({"id": draft["id"]}));
    let n = fin["number"].as_i64().unwrap();
    let mine = format!("Kürzel;Rechnungsnummer;Rechnungsdatum;Betrag\nNiMu;{n};10.01.2026;1\n");
    let p = d.call("import_preview", json!({"kind": "invoices", "text": mine, "overwrite": true}));
    assert!(errors(&p)[0].1.contains("in easyPrax abgeschlossen"), "{:?}", errors(&p));
}

/// With overwrite only the identifying column is needed (Stefan 2026-12-08): clients by Kürzel, invoices by number,
/// sessions by client + Nr.; a row that finds nothing is new if it has the usual required values, else skipped.
#[test]
fn overwrite_needs_only_the_identifying_column() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.call("import_run", json!({"kind": "clients", "text": "Nachname;Vorname;Kürzel\nMuster;Nina;NM01\nBeispiel;Paul;\n"}));

    // Clients: the Kürzel alone finds the record; without overwrite the names stay required.
    let text = "Kürzel;Telefon\nNM01;0664 1\npabe;0664 2\nXX99;0664 3\n";
    let p = d.call("import_preview", json!({"kind": "clients", "text": text}));
    assert_eq!(p["problems"][0], "Pflichtspalte fehlt: Nachname, Vorname");
    let p = d.call("import_preview", json!({"kind": "clients", "text": text, "overwrite": true}));
    assert!(p["problems"].as_array().unwrap().is_empty(), "{}", p["problems"]);
    let required: Vec<&str> = p["fields"].as_array().unwrap().iter().filter(|f| f["required"] == true).map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(required, ["kuerzel"]);
    assert_eq!((p["ok"].clone(), p["updated"].clone(), p["failed"].clone()), (json!(2), json!(2), json!(1)));
    assert_eq!(p["rows"][0]["fields"], json!(["kuerzel"]));
    let errs = errors(&p);
    assert!(errs[0].0 == 4 && errs[0].1.contains("Kürzel „XX99“ nicht gefunden") && errs[0].1.contains("Nachname, Vorname"), "{errs:?}");
    d.call("import_run", json!({"kind": "clients", "text": text, "overwrite": true}));
    let phone = |last: &str| d.list("client").into_iter().find(|c| c["last_name"] == last).unwrap()["phone"].clone();
    assert_eq!((phone("Muster"), phone("Beispiel")), (json!("0664 1"), json!("0664 2")));
    // Not found by Kürzel: with names a new record, or the existing one found by its name (which takes the Kürzel).
    let p = d.call("import_run", json!({"kind": "clients", "overwrite": true, "text": "Kürzel;Nachname;Vorname\nZZ01;Neu;Nora\nNI02;Muster;Nina\n"}));
    assert_eq!((p["created"].clone(), p["updated"].clone()), (json!(1), json!(1)));
    let clients = d.list("client");
    assert_eq!(clients.len(), 3);
    assert_eq!(clients.iter().find(|c| c["last_name"] == "Muster").unwrap()["kuerzel"], "NI02");
    let p = d.call("import_preview", json!({"kind": "clients", "overwrite": true, "text": "Kürzel;Nachname;Vorname\nZZ02;Neu;Nina2\n"}));
    assert!(p["rows"][0]["warnings"].to_string().contains("wird neu angelegt"), "{}", p["rows"][0]);

    // Sessions: client + Nr. (1 = first by date); a missing Nr. falls back to the day.
    let fields = d.list("session_field");
    let first = fields[0]["label"].as_str().unwrap().to_string();
    d.call("import_run", json!({"kind": "sessions", "text": format!("Kürzel;Datum;{first}\nNI02;10.02.2025;b\nNI02;03.02.2025;a\nNI02;17.02.2025;c\n")}));
    let nr_of = |date: &str| d.list("session").into_iter().find(|s| s["date"] == date).unwrap()["nr"].clone();
    assert_eq!((nr_of("2025-02-03"), nr_of("2025-02-10"), nr_of("2025-02-17")), (json!(1), json!(2), json!(3)));
    let text = "Kürzel;Nr.;Dauer\nNI02;2;45\nNI02;9;50\nNI02;;50\n";
    let p = d.call("import_preview", json!({"kind": "sessions", "text": text}));
    assert_eq!(p["problems"][0], "Pflichtspalte fehlt: Datum");
    let p = d.call("import_preview", json!({"kind": "sessions", "text": text, "overwrite": true}));
    assert_eq!(p["mapping"], json!(["client", "nr", "minutes"]));
    assert_eq!((p["ok"].clone(), p["updated"].clone(), p["failed"].clone()), (json!(1), json!(1), json!(2)), "{}", p["rows"]);
    let errs = errors(&p);
    assert!(errs[0].1.contains("Sitzung Nr. 9 von Nina Muster nicht gefunden") && errs[0].1.contains("Datum"), "{errs:?}");
    assert!(errs[1].1.contains("kein bestehender Eintrag") && errs[1].1.contains("Datum"), "{errs:?}");
    d.call("import_run", json!({"kind": "sessions", "text": text, "overwrite": true}));
    let minutes = |date: &str| d.list("session").into_iter().find(|s| s["date"] == date).unwrap()["minutes"].clone();
    assert_eq!(minutes("2025-02-10"), 45);
    assert_eq!(d.list("session").len(), 3);
    // An unknown Nr. with a date: found by the day; without overwrite the Nr. is ignored (warning).
    let text = "Kürzel;Nr;Datum;Dauer\nNI02;7;17.02.2025;30\n";
    let p = d.call("import_run", json!({"kind": "sessions", "text": text, "overwrite": true}));
    assert_eq!((p["created"].clone(), p["updated"].clone()), (json!(0), json!(1)));
    assert_eq!(minutes("2025-02-17"), 30);
    let p = d.call("import_preview", json!({"kind": "sessions", "text": "Kürzel;Nr;Datum\nNI02;1;01.03.2025\n"}));
    assert!(p["rows"][0]["warnings"].to_string().contains("ignoriert"), "{}", p["rows"][0]);

    // Invoices: the number alone; a number that finds nothing needs client, date and amount.
    d.call("import_run", json!({"kind": "invoices", "text": "Kürzel;Rechnungsnummer;Rechnungsdatum;Betrag\nNI02;7;03.02.2025;90\n"}));
    let text = "Rechnungsnummer;Bemerkung\n7;neu\n8;x\n";
    let p = d.call("import_preview", json!({"kind": "invoices", "text": text}));
    assert!(p["problems"][0].as_str().unwrap().starts_with("Pflichtspalte fehlt"));
    let p = d.call("import_preview", json!({"kind": "invoices", "text": text, "overwrite": true}));
    let errs = errors(&p);
    assert_eq!((p["ok"].clone(), p["updated"].clone(), p["failed"].clone()), (json!(1), json!(1), json!(1)), "{errs:?}");
    assert!(errs[0].1.contains("Rechnungsnummer 8 nicht gefunden") && errs[0].1.contains("Betrag"), "{errs:?}");
    d.call("import_run", json!({"kind": "invoices", "text": text, "overwrite": true}));
    let invoices = d.list("invoice");
    assert_eq!(invoices.len(), 1);
    let i = &invoices[0];
    assert_eq!((i["remarks"].clone(), i["amount"].clone(), i["date"].clone(), i["locked"].clone()), (json!("neu"), json!("90.00"), json!("2025-02-03"), json!(true)));
}

#[test]
fn a_thousand_rows_in_one_go() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let mut text = String::from("Nachname;Vorname;E-Mail\n");
    for i in 0..1000 {
        text.push_str(&format!("Test{i};Person;person{i}@example.at\n"));
    }
    let started = std::time::Instant::now();
    assert_eq!(d.call("import_run", json!({"kind": "clients", "text": text}))["created"], 1000);
    let mut sessions = String::from("Klient;Datum;Dauer;Notiz\n");
    for i in 0..1000 {
        sessions.push_str(&format!("person{i}@example.at;01.03.2025;50;Notiz {i}\n"));
    }
    assert_eq!(d.call("import_run", json!({"kind": "sessions", "match_by": "email", "text": sessions}))["created"], 1000);
    eprintln!("2 × 1000 rows imported in {:?}", started.elapsed());
    assert_eq!(d.list("session").len(), 1000);
}

#[test]
fn old_invoices_come_in_final() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.client("Nina", "Muster", json!({"email": "nina.muster@example.at"}));
    d.client("Paul", "Beispiel", json!({}));
    let text = "Klient\tRechnungsnummer\tDatum\tBetrag\tArt\tZahlungsart\tBezahlt am\tBemerkung\n\
                NiMu\t2025001\t03.02.2025\t95,00\tTherapie\tÜberweisung\t10.02.2025\talt\n\
                nimu\t2025002\t10.02.2025\t190\t\t\t\t\n\
                PaBe\t2025003\t11.02.2025\t50\tErstgespräch\tBar\t\t\n\
                PaBe\t2025003\t12.02.2025\t95\t\tScheck\tja\t\n\
                Niemand\t2025004\t12.02.2025\t95\t\t\t\t\n\
                NiMu\t2025005\t12.02.2025\tviel\t\t\t\t\n";
    let preview = d.call("import_preview", json!({"kind": "invoices", "text": text}));
    assert_shape("ImportPreview", &preview);
    assert_eq!(preview["mapping"], json!(["client", "number", "date", "amount", "kind", "payment_method", "paid_on", "remarks"]));
    let errs = errors(&preview);
    assert_eq!((preview["ok"].clone(), preview["failed"].clone()), (json!(4), json!(2)), "{errs:?}");
    assert!(errs.iter().any(|(l, e)| *l == 6 && e.contains("nicht gefunden")), "{errs:?}");
    assert!(errs.iter().any(|(l, e)| *l == 7 && e.contains("kein Betrag")), "{errs:?}");
    let row4 = preview["rows"][3]["warnings"].to_string();
    assert!(row4.contains("mehrfach") && row4.contains("Scheck") && row4.contains("Rechnungsdatum"), "{row4}");
    assert!(d.list("invoice").is_empty());

    let result = d.call("import_run", json!({"kind": "invoices", "text": text}));
    assert_eq!((result["created"].clone(), result["skipped"].clone()), (json!(4), json!(2)));
    let invoices = d.list("invoice");
    assert_eq!(invoices.len(), 4);
    let first = invoices.iter().find(|i| i["number"] == 2025001).unwrap();
    assert_eq!((first["locked"].clone(), first["status"].clone(), first["paid_on"].clone(), first["amount"].clone()), (json!(true), json!("bezahlt"), json!("2025-02-10"), json!("95.00")));
    assert_eq!(first["remarks"], "alt");
    let second = invoices.iter().find(|i| i["number"] == 2025002).unwrap();
    assert_eq!((second["is_open"].clone(), second["kind"].clone()), (json!(true), json!("T")), "transfer without paid date: open");
    let cash = invoices.iter().find(|i| i["date"] == "2025-02-11").unwrap();
    assert_eq!((cash["status"].clone(), cash["kind"].clone()), (json!("bar"), json!("E")));
    let later = invoices.iter().find(|i| i["date"] == "2025-02-12").unwrap();
    assert_eq!((later["payment_method"].clone(), later["paid_on"].clone()), (json!("U"), json!("2025-02-12")));
    // A final invoice stays final; its PDF is made fresh on request.
    assert_eq!(d.code("invoice_finalize", json!({"id": first["id"]})), "invoice_locked");
    assert!(d.call("invoice_pdf", json!({"id": first["id"]}))["pdf"].as_str().unwrap().len() > 1000);
    // Imported numbers count: the next new invoice of 2025 follows them; importing again skips them.
    let again = d.call("import_preview", json!({"kind": "invoices", "text": text}));
    assert_eq!(again["ok"], 0);
    assert_eq!(d.code("import_run", json!({"kind": "invoices", "text": text})), "invalid");
}

/// Word files (.docx) from a folder become session notes; the file name names client and date.
#[test]
fn word_files_become_session_notes() {
    use std::io::Write;
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let nina = d.client("Nina", "Muster", json!({}));
    d.client("Paul", "Beispiel", json!({"kuerzel": "PB1"}));
    let field = d.list("session_field")[1].clone();
    let field_id = field["id"].as_str().unwrap().to_string();
    // A session on 03.02.2025 already exists with that field empty: it takes the text.
    let existing = d.save("session", None, json!({"client_id": nina, "date": "2025-02-03", "minutes": 50}));

    let dir = tempfile::tempdir().unwrap();
    let docx = |name: &str, paragraphs: &[&str]| {
        let body: String = paragraphs.iter().map(|p| format!("<w:p><w:r><w:t>{p}</w:t></w:r></w:p>")).collect();
        let xml = format!(r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#);
        let mut zip = zip::ZipWriter::new(std::fs::File::create(dir.path().join(name)).unwrap());
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.finish().unwrap();
    };
    docx("X_NiMu_03.02.2025.docx", &["Anliegen", "zweiter Absatz"]);
    docx("X_PB1_10.02.2025.docx", &["Paul kurz"]);
    docx("X_NiMu_31.02.2025.docx", &["falsches Datum"]);
    docx("X_ZzZz_01.03.2025.docx", &["unbekannt"]);
    docx("Notizen.docx", &["passt nicht"]);
    docx("X_NiMu_17.02.2025.docx", &[]);
    std::fs::write(dir.path().join("X_NiMu_24.02.2025.doc"), b"old").unwrap();
    std::fs::write(dir.path().join("~$_NiMu_03.02.2025.docx"), b"lock file").unwrap();

    assert_eq!(d.code("import_word_preview", json!({"pattern": "X_$kürzel_$datum[dd.mm.yyyy]", "field_id": field_id})), "invalid", "no folder chosen yet");
    let folder = d.call("import_word_folder", json!({"path": dir.path().to_string_lossy()}));
    assert_eq!((folder["files"].clone(), folder["old_format"].clone()), (json!(6), json!(1)));
    let args = json!({"pattern": "X_$kürzel_$datum[dd.mm.yyyy]", "field_id": field_id});
    let preview = d.call("import_word_preview", args.clone());
    assert_shape("WordPreview", &preview);
    assert_shape("WordRow", &preview["rows"][0]);
    let row = |file: &str| preview["rows"].as_array().unwrap().iter().find(|r| r["file"] == file).unwrap().clone();
    assert_eq!((preview["ok"].clone(), preview["failed"].clone()), (json!(2), json!(5)), "{preview}");
    assert_eq!((row("X_NiMu_03.02.2025.docx")["action"].clone(), row("X_NiMu_03.02.2025.docx")["client"].clone()), (json!("fill"), json!("Nina Muster")));
    assert_eq!(row("X_PB1_10.02.2025.docx")["action"], "new");
    assert!(row("X_NiMu_31.02.2025.docx")["errors"].to_string().contains("kein gültiges Datum"));
    assert!(row("X_ZzZz_01.03.2025.docx")["errors"].to_string().contains("keine Klient:in"));
    assert!(row("Notizen.docx")["errors"].to_string().contains("passt nicht"));
    assert!(row("X_NiMu_17.02.2025.docx")["errors"].to_string().contains("keinen Text"));
    assert!(row("X_NiMu_24.02.2025.doc")["errors"].to_string().contains(".docx"));
    assert_eq!(d.list("session").len(), 1, "the preview writes nothing");

    let result = d.call("import_word_run", args.clone());
    assert_shape("WordResult", &result);
    assert_eq!((result["created"].clone(), result["filled"].clone(), result["skipped"].clone()), (json!(1), json!(1), json!(5)));
    let filled = d.call("get", json!({"type": "session", "id": existing["id"]}));
    assert_eq!(filled["entries"][&field_id]["text"], "Anliegen\nzweiter Absatz");
    assert_eq!(filled["minutes"], 50, "the rest of the session stays");
    assert_eq!(d.list("session").len(), 2);
    // Again: the same text is already there, nothing to take over.
    assert_eq!(d.call("import_word_preview", args.clone())["ok"], 0);
    assert_eq!(d.code("import_word_run", args.clone()), "invalid");
    // A bad pattern is a whole-table problem; locking forgets the folder.
    assert!(d.call("import_word_preview", json!({"pattern": "$datum", "field_id": field_id}))["problems"][0].as_str().unwrap().contains("$kürzel"));
    d.call("lock", json!({}));
    assert_eq!(d.code("import_word_preview", args), "locked");
}

/// A whole SVNR gives 4 digits and the birth date (Stefan 2026-12-17); the row's or record's own birth date stays.
#[test]
fn whole_svnr_is_split() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let text = "Nachname;Vorname;SVNR;Geburtsdatum\nMuster;Nina;1234 050390;\nBeispiel;Paul;5678060491;07.05.1991\nProbe;Kim;4321;\n";
    let p = d.call("import_preview", json!({"kind": "clients", "text": text}));
    assert_eq!((p["rows"][0]["values"]["svnr"].as_str(), p["rows"][0]["values"]["birth_date"].as_str()), (Some("1234"), Some("1990-03-05")));
    assert!(p["rows"][1]["warnings"][0].as_str().unwrap().contains("unverändert"), "{p}");
    d.call("import_run", json!({"kind": "clients", "text": text}));
    let clients = d.list("client");
    let got = |name: &str| {
        let c = clients.iter().find(|c| c["last_name"] == name).unwrap();
        (c["svnr_full"].as_str().unwrap().to_string(), c["birth_date"].clone())
    };
    assert_eq!(got("Muster"), ("1234 050390".into(), json!("1990-03-05")));
    assert_eq!(got("Beispiel"), ("5678060491".into(), json!("1991-05-07")));
    assert_eq!(got("Probe"), ("4321".into(), Value::Null));
}
