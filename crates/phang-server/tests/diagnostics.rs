//! The diagnostics export (`GET /api/diagnostics.zip`), opened and read: the golden case
//! `1110-diagnostics-zip` can only compare its headers. Sellers send this file to others, so no
//! cookie, stream key or proxy password may be in it.

use std::collections::BTreeMap;
use std::io::Read;

use phang_server::server::{self, Config, Engine};
use serde_json::Value;

/// Every file of the archive, found through its central directory, with its checksum checked.
fn unzip(zip: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let u16_at = |i: usize| usize::from(u16::from_le_bytes(zip[i..i + 2].try_into().unwrap()));
    let u32_at = |i: usize| u32::from_le_bytes(zip[i..i + 4].try_into().unwrap());
    let end = zip.len() - 22;
    assert_eq!(&zip[end..end + 4], b"PK\x05\x06");
    let mut at = u32_at(end + 16) as usize;
    let mut files = BTreeMap::new();
    for _ in 0..u16_at(end + 10) {
        assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
        let (crc, packed, size) = (u32_at(at + 16), u32_at(at + 20), u32_at(at + 24));
        let (name_len, local) = (u16_at(at + 28), u32_at(at + 42) as usize);
        let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
        assert_eq!(&zip[local..local + 4], b"PK\x03\x04", "{name}");
        let start = local + 30 + u16_at(local + 26) + u16_at(local + 28);
        let mut data = Vec::new();
        flate2::read::DeflateDecoder::new(&zip[start..start + packed as usize])
            .read_to_end(&mut data)
            .unwrap();
        assert_eq!(data.len(), size as usize, "{name}");
        assert_eq!(crc32fast::hash(&data), crc, "{name}");
        assert!(files.insert(name, data).is_none());
        at += 46 + name_len + u16_at(at + 30) + u16_at(at + 32);
    }
    assert_eq!(at, end);
    files
}

async fn send(engine: &Engine, method: &str, path: &str, body: &str) -> Vec<u8> {
    let (status, answer) = engine
        .call(method, path, Some(body.as_bytes().to_vec()))
        .await;
    assert!(
        (200..300).contains(&status),
        "{method} {path}: {status} {}",
        String::from_utf8_lossy(&answer)
    );
    answer.to_vec()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_export_holds_and_what_it_must_not() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let engine = server::start(Config {
        data_dir: data.to_string_lossy().into_owned(),
        web_dir: String::new(),
        port: 0,
    })
    .await
    .unwrap();

    let made = send(&engine, "POST", "/api/accounts", r#"{"name":"ร้านทดสอบ"}"#).await;
    let made: Value = serde_json::from_slice(&made).unwrap();
    let id = made["id"].as_str().unwrap();
    let account = format!("/api/accounts/{id}");
    send(
        &engine,
        "PUT",
        &account,
        r#"{"streamKey":"stream-key-secret"}"#,
    )
    .await;
    send(
        &engine,
        "POST",
        &format!("{account}/cookie"),
        r#"{"cookie":"sessionid=cookie-secret","verify":false}"#,
    )
    .await;
    send(
        &engine,
        "PUT",
        &format!("{account}/options"),
        r#"{"proxyUrl":"http://user:proxy-secret@127.0.0.1:9"}"#,
    )
    .await;
    let sealed: [String; 2] = {
        let c = rusqlite::Connection::open(data.join("phanglive.db")).unwrap();
        c.execute_batch(&format!(
            "INSERT INTO sessions(id,account_id,account_name,state,started_at,ended_at,end_reason)
               VALUES('s1','{id}','ร้านทดสอบ','stopped','2026-01-01T00:00:00Z','2026-01-01T01:00:00Z','manual');
             INSERT INTO session_logs(session_id,at,level,stage,message)
               VALUES('s1','2026-01-01T00:00:00Z','info','start','เริ่มไลฟ์');"
        ))
        .unwrap();
        c.query_row(
            "SELECT cookie_enc, stream_key_enc FROM accounts WHERE id=?",
            [id],
            |r| Ok([r.get(0)?, r.get(1)?]),
        )
        .unwrap()
    };
    assert!(sealed.iter().all(|s| !s.is_empty()));

    let (status, zip) = engine.call("GET", "/api/diagnostics.zip", None).await;
    assert_eq!(status, 200);
    let files = unzip(&zip);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "accounts.json",
            "audit.json",
            "logs/s1.json",
            "sessions.json",
            "system.json"
        ]
    );
    let json = |name: &str| -> Value { serde_json::from_slice(&files[name]).unwrap() };
    assert_eq!(json("system.json")["liveCount"], 0);
    let accounts = json("accounts.json");
    assert_eq!(accounts[0]["name"], "ร้านทดสอบ");
    for set in ["hasCookie", "hasStreamKey", "proxy"] {
        assert_eq!(accounts[0][set], true, "{set}");
    }
    assert_eq!(json("sessions.json")[0]["id"], "s1");
    assert_eq!(json("logs/s1.json")[0]["message"], "เริ่มไลฟ์");
    assert!(!json("audit.json").as_array().unwrap().is_empty());

    for (name, content) in &files {
        let text = String::from_utf8_lossy(content);
        for secret in ["cookie-secret", "stream-key-secret", "proxy-secret"]
            .into_iter()
            .chain(sealed.iter().map(String::as_str))
        {
            assert!(!text.contains(secret), "{name} holds {secret}");
        }
    }
    engine.shutdown().await;
}
