//! `phanglive --team`: a command for the terminal, to update the computers with the same sync code
//! from this one (`scripts/team-update.sh` finds the app and runs it).
//!
//! ```text
//! phanglive --team                    who is there, with which version, and how an update goes
//! phanglive --team update             ask every other computer to install the newest release
//! phanglive --team update 1a2b3c4d    only that one
//! phanglive --team cancel             ask nobody any more
//! ```
//!
//! It never opens the app, so it can run next to it. What the others do with it: `update.rs`.

use std::path::Path;

use reqwest::Method;
use serde_json::{Value, json};

use crate::hosts::roster::as_this_computer;
use crate::update::new_enough;
use crate::{cloud, paths, sales};

const HELP: &str = "ใช้แบบนี้:
  --team                 ดูว่ามีเครื่องไหนบ้าง ใช้รุ่นอะไร
  --team update          สั่งทุกเครื่องอื่นให้อัปเดตเป็นรุ่นล่าสุด
  --team update <รหัส>    สั่งเฉพาะเครื่องนั้น
  --team cancel          ยกเลิกคำสั่ง";

/// The exit code, when this run is only the command.
pub fn run_if_asked() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--team") {
        return None;
    }
    let args: Vec<String> = args.collect();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let base = home.map(|h| h.join("Library/Application Support"));
    let data = paths::data_dir(std::env::var_os("PHANGLIVE_DATA"), base);
    let done = data
        .ok_or_else(|| "ไม่พบโฟลเดอร์ข้อมูลของแอป".to_string())
        .and_then(|d| tauri::async_runtime::block_on(run(&d, &args)));
    Some(match done {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    })
}

async fn run(data: &Path, args: &[String]) -> Result<String, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [] | ["list"] => {}
        ["update", ref ids @ ..] => {
            let to = newest().await?;
            let ids = (!ids.is_empty()).then_some(ids);
            let body = json!({"to": to, "ids": ids});
            let r = as_this_computer(data, Method::POST, "/v1/team/update", Some(body)).await?;
            println!("สั่งอัปเดตเป็น {to} แล้ว {} เครื่อง\n", r["asked"]);
        }
        ["cancel"] => {
            as_this_computer(data, Method::DELETE, "/v1/team/update", None).await?;
            println!("ยกเลิกแล้ว\n");
        }
        _ => return Err(HELP.into()),
    }
    let team = as_this_computer(data, Method::GET, "/v1/team", None).await?;
    Ok(table(&team, sales::now_ms()))
}

/// The version in the release feed the apps update from.
async fn newest() -> Result<String, String> {
    let conf: Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).map_err(|e| e.to_string())?;
    let feed = conf["plugins"]["updater"]["endpoints"][0].as_str();
    let get = cloud::http().get(feed.ok_or("no feed")?).send().await;
    let feed = match get.and_then(reqwest::Response::error_for_status) {
        Ok(r) => r.bytes().await,
        Err(e) => Err(e),
    }
    .map_err(|e| format!("ดูรุ่นล่าสุดไม่ได้: {e}"))?;
    let feed: Value = serde_json::from_slice(&feed).map_err(|e| e.to_string())?;
    let v = feed["version"].as_str().ok_or("ดูรุ่นล่าสุดไม่ได้")?;
    Ok(v.trim_start_matches('v').to_string())
}

fn table(team: &Value, now: i64) -> String {
    let mut out = String::new();
    for c in team["computers"].as_array().into_iter().flatten() {
        let s = |v: &Value| v.as_str().unwrap_or("?").to_string();
        let me = if c["me"] == true {
            " (เครื่องนี้)"
        } else {
            ""
        };
        let seen =
            c["seen"].as_i64().map_or("ยังไม่เคยเห็น".into(), |t| {
                ago(now - t)
            });
        out += &format!(
            "{}{me}  รุ่น {}  เห็นล่าสุด{seen}",
            s(&c["id"]),
            s(&c["version"])
        );
        let u = &c["update"];
        if u.is_object() {
            let to = s(&u["to"]);
            let how = if new_enough(&s(&c["version"]), &to) {
                "เสร็จแล้ว".to_string()
            } else {
                match u["state"].as_str() {
                    Some("waiting") => "รออยู่".into(),
                    Some("installing") => "กำลังติดตั้ง".into(),
                    Some("failed") => "ไม่สำเร็จ".into(),
                    _ => "ส่งคำสั่งแล้ว รอเครื่องนั้นรับ".to_string(),
                }
            };
            out += &format!("\n          อัปเดตเป็น {to}: {how}");
            if let Some(n) = u["note"].as_str().filter(|_| how != "เสร็จแล้ว") {
                out += &format!(" ({n})");
            }
        }
        out.push('\n');
    }
    if out.is_empty() {
        out = "ยังไม่มีเครื่องในทีม\n".into();
    }
    out.trim_end().to_string()
}

fn ago(ms: i64) -> String {
    match ms / 60_000 {
        ..=0 => "เมื่อกี้".into(),
        m @ 1..=59 => format!(" {m} นาทีก่อน"),
        m @ 60..=1439 => format!(" {} ชม.ก่อน", m / 60),
        m => format!(" {} วันก่อน", m / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_says_how_each_update_goes() {
        let c = |id: &str, v: &str, update: Value| json!({"id": id, "me": id == "a", "version": v, "seen": 0, "update": update});
        let u = |state: &str, note: Value| json!({"to": "0.13.0", "at": 1, "state": state, "note": note});
        let t = table(
            &json!({"computers": [
                c("a", "0.13.0", Value::Null),
                c("b", "0.13.0", u("installing", json!("x"))),
                c("c", "0.12.0", u("waiting", json!("live"))),
                c("d", "0.12.0", u("asked", Value::Null)),
            ]}),
            5 * 60_000,
        );
        let want = "a (เครื่องนี้)  รุ่น 0.13.0  เห็นล่าสุด 5 นาทีก่อน
b  รุ่น 0.13.0  เห็นล่าสุด 5 นาทีก่อน
          อัปเดตเป็น 0.13.0: เสร็จแล้ว
c  รุ่น 0.12.0  เห็นล่าสุด 5 นาทีก่อน
          อัปเดตเป็น 0.13.0: รออยู่ (live)
d  รุ่น 0.12.0  เห็นล่าสุด 5 นาทีก่อน
          อัปเดตเป็น 0.13.0: ส่งคำสั่งแล้ว รอเครื่องนั้นรับ";
        assert_eq!(t, want);
        assert_eq!(table(&json!({}), 0), "ยังไม่มีเครื่องในทีม");
    }
}
