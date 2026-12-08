//! cookieGET against a local mock server on 127.0.0.1 only. No request ever leaves this machine:
//! the production policy is exercised only on inputs it rejects before connecting.

use std::time::Duration;

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn gz(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("Location", to)
}

async fn mock_get(server: &MockServer, p: &str, resp: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(resp)
        .mount(server)
        .await;
}

// ---------- allow-list (no network) ----------

fn tiktok_accepts(raw: &str) -> bool {
    HostPolicy::TikTok.raw_ok(raw) && Url::parse(raw).is_ok_and(|u| HostPolicy::TikTok.url_ok(&u))
}

#[test]
fn allow_list_accepts_tiktok_hosts_like_go() {
    for ok in [
        "https://www.tiktok.com/node-webapp/api/common-app-context",
        "https://tiktok.com",
        "HTTPS://WWW.TIKTOK.COM/",
        "https://shop.tiktok.com/api?x=%zz", // Go keeps the query raw
        "https://user:pw@m.tiktok.com:8443/a?b#c",
        "https://www.tiktok.com/%41",
        PROFILE_URL,
        ACCOUNT_INFO_URL,
    ] {
        assert!(tiktok_accepts(ok), "{ok}");
    }
}

#[tokio::test]
async fn allow_list_rejects_like_go_before_any_request() {
    let c = CookieClient::new().unwrap();
    for bad in [
        "",
        "http://www.tiktok.com/",
        "ftp://www.tiktok.com/",
        "https://evil.com/",
        "https://tiktok.com.evil.com/",
        "https://eviltiktok.com/",
        "https://evil.com#.tiktok.com",
        "https://evil.com?.tiktok.com",
        "https://www.tiktok.com@evil.com/",
        // WHATWG would read these as www.tiktok.com; Go's url.Parse rejects them.
        "https:www.tiktok.com/",
        "https:/www.tiktok.com/",
        "https:///www.tiktok.com/",
        "https://www.tiktok.com\\@evil.com/",
        "https://evil.com\\.tiktok.com/",
        "https://www%2etiktok%2ecom/",
        "https://www.tik\ttok.com/",
        " https://www.tiktok.com/",
        "https://www.tiktok\u{3002}com/",
        "https://www.tiktok.com/%zz",
        "https://www.tiktok.com:abc/",
        "https://[::1]/",
        "https://127.0.0.1/",
    ] {
        let err = c
            .cookie_get(bad, "sessionid=fake", "", 0, "")
            .await
            .unwrap_err();
        assert_eq!(err, CookieGetError::HostNotAllowed, "{bad:?}");
        assert_eq!(err.to_string(), "ใช้ได้เฉพาะที่อยู่ https://*.tiktok.com");
    }
}

#[test]
fn cookie_forwarding_rule_matches_go() {
    assert!(is_domain_or_subdomain("www.tiktok.com", "www.tiktok.com"));
    assert!(is_domain_or_subdomain("m.www.tiktok.com", "www.tiktok.com"));
    assert!(is_domain_or_subdomain("www.tiktok.com", "tiktok.com"));
    // www → us: Go drops the Cookie header (us.tiktok.com is not under www.tiktok.com).
    assert!(!is_domain_or_subdomain("us.tiktok.com", "www.tiktok.com"));
    assert!(!is_domain_or_subdomain("xtiktok.com", "tiktok.com"));
}

// ---------- proxy ----------

#[test]
fn proxy_text_is_read_like_go_client_for() {
    use ProxyChoice::*;
    for (input, want) in [
        ("", Direct),
        ("   ", Direct),
        ("127.0.0.1:8080", Direct),   // Go: parse error → no proxy
        ("proxy.local:8080", Direct), // Go: scheme "proxy.local", no host → no proxy
        ("http://", Direct),
        ("http:proxy:8080", Direct),
        (
            "http://proxy.local:8080",
            Via("http://proxy.local:8080".into()),
        ),
        (
            " HTTP://u:p@proxy.local:3128 ",
            Via("http://u:p@proxy.local:3128".into()),
        ),
        (
            "https://proxy.local:443",
            Via("https://proxy.local:443".into()),
        ),
        (
            "socks5://127.0.0.1:1080",
            Via("socks5://127.0.0.1:1080".into()),
        ),
        (
            "socks5h://u:p@127.0.0.1:1080",
            Via("socks5h://u:p@127.0.0.1:1080".into()),
        ),
        ("ftp://proxy.local:21", Via("ftp://proxy.local:21".into())),
    ] {
        assert_eq!(parse_proxy(input), want, "{input:?}");
    }
}

#[test]
fn proxy_clients_build_and_bad_schemes_fail() {
    let c = CookieClient::new().unwrap();
    for ok in [
        "http://127.0.0.1:3128",
        "https://127.0.0.1:3128",
        "socks5://127.0.0.1:1080",
        "socks5h://u:p@127.0.0.1:1080",
    ] {
        assert!(c.client_for(ok).is_ok(), "{ok}");
    }
    assert_eq!(c.proxied.lock().unwrap().len(), 4);
    c.client_for("http://127.0.0.1:3128").unwrap();
    assert_eq!(c.proxied.lock().unwrap().len(), 4, "cached per proxy");
    let err = c.client_for("ftp://127.0.0.1:21").unwrap_err();
    assert!(matches!(err, CookieGetError::Proxy { .. }), "{err:?}");
}

#[tokio::test]
async fn request_goes_through_http_proxy() {
    // The mock plays the proxy: an http-proxied GET arrives in absolute form at the proxy.
    let proxy = MockServer::start().await;
    mock_get(
        &proxy,
        "/via-proxy",
        ResponseTemplate::new(200).set_body_string("proxied"),
    )
    .await;
    let c = CookieClient::for_loopback_tests("http://127.0.0.1:9");
    let (res, body) = c
        .cookie_get(
            "http://127.0.0.1:9/via-proxy",
            "sessionid=fake",
            "",
            0,
            &proxy.uri(),
        )
        .await
        .unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(body, b"proxied");
    let reqs = proxy.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].headers.get("cookie").unwrap(), "sessionid=fake");
}

// ---------- headers ----------

#[tokio::test]
async fn sends_the_same_headers_as_go() {
    let s = MockServer::start().await;
    mock_get(&s, "/h", ResponseTemplate::new(200).set_body_string("ok")).await;
    let c = CookieClient::for_loopback_tests(&s.uri());
    let u = format!("{}/h", s.uri());
    let (res, _) = c
        .cookie_get(&u, "sessionid=fake-1; tt_csrf_token=x", "", 0, "")
        .await
        .unwrap();
    assert_eq!(res.status, 200);
    let reqs = s.received_requests().await.unwrap();
    let h = &reqs[0].headers;
    for (name, want) in [
        ("user-agent", BROWSER_UA),
        ("cookie", "sessionid=fake-1; tt_csrf_token=x"),
        ("accept", "application/json, text/plain, */*"),
        ("accept-language", "th-TH,th;q=0.9,en;q=0.8"),
        ("accept-encoding", "gzip"),
        ("referer", "https://www.tiktok.com/"),
    ] {
        assert_eq!(
            h.get(name).map(|v| v.to_str().unwrap()),
            Some(want),
            "{name}"
        );
    }

    // Own UA is used as-is; an empty cookie sends no Cookie header.
    c.cookie_get(&u, "", "MyUA/1.0", 0, "").await.unwrap();
    let reqs = s.received_requests().await.unwrap();
    let last = reqs.last().unwrap();
    assert_eq!(last.headers.get("user-agent").unwrap(), "MyUA/1.0");
    assert!(last.headers.get("cookie").is_none());
}

#[tokio::test]
async fn control_characters_in_cookie_fail_like_go() {
    let s = MockServer::start().await;
    let c = CookieClient::for_loopback_tests(&s.uri());
    let u = format!("{}/h", s.uri());
    let err = c.cookie_get(&u, "a=b\nc=d", "", 0, "").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("Get \"{u}\": net/http: invalid header field value for \"Cookie\"")
    );
    assert!(s.received_requests().await.unwrap().is_empty());
}

// ---------- redirects ----------

#[tokio::test]
async fn follows_four_redirects_and_refuses_the_fifth_like_go() {
    let s = MockServer::start().await;
    for i in 1..=5 {
        mock_get(&s, &format!("/r{i}"), redirect(&format!("/r{}", i + 1))).await;
    }
    mock_get(&s, "/r6", ResponseTemplate::new(200).set_body_string("end")).await;
    let c = CookieClient::for_loopback_tests(&s.uri());

    // /r2 → r3 → r4 → r5 → r6: four redirects, allowed.
    let (res, body) = c
        .cookie_get(&format!("{}/r2", s.uri()), "sessionid=fake", "", 0, "")
        .await
        .unwrap();
    assert_eq!((res.status, body.as_slice()), (200, &b"end"[..]));
    assert_eq!(res.final_url, format!("{}/r6", s.uri()));
    assert!(!res.logged_out);

    // /r1 → … → r6 needs five: Go's CheckRedirect (len(via) >= 5) refuses the fifth.
    let err = c
        .cookie_get(&format!("{}/r1", s.uri()), "sessionid=fake", "", 0, "")
        .await
        .unwrap_err();
    assert_eq!(
        err,
        CookieGetError::TooManyRedirects {
            location: "/r6".into()
        }
    );
    assert_eq!(err.to_string(), "Get \"/r6\": too many redirects");
}

#[tokio::test]
async fn refuses_redirects_off_the_allowed_hosts() {
    let s = MockServer::start().await;
    let port = s.address().port();
    let other_host = format!("http://localhost:{port}/stolen");
    mock_get(&s, "/to-localhost", redirect(&other_host)).await;
    mock_get(&s, "/to-https", redirect("https://evil.example/")).await;
    mock_get(&s, "/stolen", ResponseTemplate::new(200)).await;
    let c = CookieClient::for_loopback_tests(&s.uri());

    for (p, loc) in [
        ("/to-localhost", other_host.as_str()),
        ("/to-https", "https://evil.example/"),
    ] {
        let err = c
            .cookie_get(&format!("{}{p}", s.uri()), "sessionid=fake", "", 0, "")
            .await
            .unwrap_err();
        assert_eq!(
            err,
            CookieGetError::RedirectNotAllowed {
                location: loc.into()
            }
        );
        assert!(err.to_string().contains("ไม่ได้ตามไป"), "{err}");
    }
    let reqs = s.received_requests().await.unwrap();
    assert!(
        reqs.iter().all(|r| r.url.path() != "/stolen"),
        "redirect must not be followed"
    );
}

#[tokio::test]
async fn redirect_onto_login_marks_logged_out_but_a_direct_login_url_does_not() {
    let s = MockServer::start().await;
    mock_get(&s, "/api", redirect("/Passport/Login?next=x")).await;
    mock_get(
        &s,
        "/Passport/Login",
        ResponseTemplate::new(200).set_body_string("<html>"),
    )
    .await;
    let c = CookieClient::for_loopback_tests(&s.uri());

    let (res, _) = c
        .cookie_get(&format!("{}/api", s.uri()), "sessionid=fake", "", 0, "")
        .await
        .unwrap();
    assert!(res.logged_out);
    assert_eq!(res.final_url, format!("{}/Passport/Login?next=x", s.uri()));

    let (res, _) = c
        .cookie_get(&format!("{}/Passport/Login?next=x", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert!(!res.logged_out);
}

#[tokio::test]
async fn redirect_without_location_is_the_answer() {
    let s = MockServer::start().await;
    mock_get(
        &s,
        "/r",
        ResponseTemplate::new(302).set_body_string("no location"),
    )
    .await;
    let c = CookieClient::for_loopback_tests(&s.uri());
    let (res, body) = c
        .cookie_get(&format!("{}/r", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert_eq!(res.status, 302);
    assert_eq!(body, b"no location");
}

// ---------- body: gzip, limits, text ----------

#[tokio::test]
async fn gzip_is_decoded_by_hand_like_go() {
    let s = MockServer::start().await;
    let json = br#"{"statusCode":0,"user":{"uniqueId":"fake_shop"}}"#;
    mock_get(
        &s,
        "/gz",
        ResponseTemplate::new(200)
            .insert_header("Content-Encoding", "GZIP")
            .insert_header("Content-Type", "application/json; charset=utf-8")
            .set_body_bytes(gz(json)),
    )
    .await;
    let mut two = gz(b"part1-");
    two.extend(gz("ส่วนสอง".as_bytes()));
    mock_get(
        &s,
        "/gz2",
        ResponseTemplate::new(200)
            .insert_header("Content-Encoding", "gzip")
            .set_body_bytes(two),
    )
    .await;
    // Labelled gzip but plain: Go's gzip.NewReader fails on the header and the body is read as is.
    mock_get(
        &s,
        "/notgz",
        ResponseTemplate::new(200)
            .insert_header("Content-Encoding", "gzip")
            .set_body_string("plain text, not gzip"),
    )
    .await;
    // Cut short: what was decoded before the break is kept (Go ignores the ReadAll error).
    let big: Vec<u8> = (0..200_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let mut cut = gz(&big);
    cut.truncate(cut.len() / 2);
    mock_get(
        &s,
        "/gzcut",
        ResponseTemplate::new(200)
            .insert_header("Content-Encoding", "gzip")
            .set_body_bytes(cut),
    )
    .await;
    let c = CookieClient::for_loopback_tests(&s.uri());

    let (res, body) = c
        .cookie_get(&format!("{}/gz", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert_eq!(body, json);
    assert_eq!(res.content_type, "application/json; charset=utf-8");
    let (_, body) = c
        .cookie_get(&format!("{}/gz2", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert_eq!(String::from_utf8(body).unwrap(), "part1-ส่วนสอง");
    let (_, body) = c
        .cookie_get(&format!("{}/notgz", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert_eq!(body, b"plain text, not gzip");
    let (res, body) = c
        .cookie_get(&format!("{}/gzcut", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert_eq!(res.status, 200);
    assert!(!body.is_empty() && body.len() < big.len() && big.starts_with(&body));
}

#[tokio::test]
async fn body_is_capped_at_4_mib_and_text_at_max_body() {
    let s = MockServer::start().await;
    mock_get(
        &s,
        "/big",
        ResponseTemplate::new(200).set_body_bytes(vec![b'a'; 5 << 20]),
    )
    .await;
    let mut zipped_big = vec![b'z'; 6 << 20];
    zipped_big[0] = b'{';
    mock_get(
        &s,
        "/gzbig",
        ResponseTemplate::new(200)
            .insert_header("Content-Encoding", "gzip")
            .set_body_bytes(gz(&zipped_big)),
    )
    .await;
    // 3 Thai characters = 9 bytes; cutting at 4 bytes splits the second one after 1 byte.
    mock_get(
        &s,
        "/thai",
        ResponseTemplate::new(200).set_body_string("ผังไ"),
    )
    .await;
    let c = CookieClient::for_loopback_tests(&s.uri());

    let (res, body) = c
        .cookie_get(&format!("{}/big", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert_eq!(body.len(), 4 << 20);
    assert!(!res.truncated, "max_body 0 = no text limit");
    let (_, body) = c
        .cookie_get(&format!("{}/gzbig", s.uri()), "", "", 0, "")
        .await
        .unwrap();
    assert_eq!(body.len(), 4 << 20);

    let (res, body) = c
        .cookie_get(&format!("{}/thai", s.uri()), "", "", 4, "")
        .await
        .unwrap();
    assert!(res.truncated);
    assert_eq!(body, "ผังไ".as_bytes(), "raw body is not cut");
    // Go: string(body[:4]) → JSON prints one U+FFFD per invalid byte.
    assert_eq!(res.body, "ผ\u{FFFD}");
    let (res, _) = c
        .cookie_get(&format!("{}/thai", s.uri()), "", "", 5, "")
        .await
        .unwrap();
    assert_eq!(res.body, "ผ\u{FFFD}\u{FFFD}");
}

#[tokio::test]
async fn whole_call_has_a_deadline() {
    let s = MockServer::start().await;
    mock_get(
        &s,
        "/slow",
        ResponseTemplate::new(200).set_delay(Duration::from_secs(3)),
    )
    .await;
    let mut c = CookieClient::for_loopback_tests(&s.uri());
    c.timeout = Duration::from_millis(300);
    let u = format!("{}/slow", s.uri());
    let err = c.cookie_get(&u, "", "", 0, "").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "Get \"{u}\": context deadline exceeded (Client.Timeout exceeded while awaiting headers)"
        )
    );
}

#[tokio::test]
async fn connection_failure_is_an_error() {
    // Port 9 on loopback: nothing listens there in the test environment.
    let c = CookieClient::for_loopback_tests("http://127.0.0.1:9");
    let err = c
        .cookie_get("http://127.0.0.1:9/x", "", "", 0, "")
        .await
        .unwrap_err();
    assert!(matches!(err, CookieGetError::Network { .. }), "{err:?}");
    assert!(
        err.to_string()
            .starts_with("Get \"http://127.0.0.1:9/x\": "),
        "{err}"
    );
}

// ---------- fetchProfile ----------

const APP_CTX: &str = "/node-webapp/api/common-app-context";
const ACCT_INFO: &str = "/passport/web/account/info/";

#[tokio::test]
async fn fetch_profile_paths_match_go() {
    struct Case {
        name: &'static str,
        first: ResponseTemplate,
        second: Option<ResponseTemplate>,
        want: Verdict,
        want_handle: &'static str,
        want_http_path: &'static str,
    }
    let ok_json = r#"{"statusCode":0,"user":{"uniqueId":"fake_shop","nickName":"ร้านทดสอบ","uid":"7000000000000000001"}}"#;
    let cases = vec![
        Case {
            name: "first answer ok",
            first: ResponseTemplate::new(200).set_body_string(ok_json),
            second: None,
            want: Verdict::Ok,
            want_handle: "fake_shop",
            want_http_path: APP_CTX,
        },
        Case {
            name: "401 expired",
            first: ResponseTemplate::new(401),
            second: None,
            want: Verdict::Expired,
            want_handle: "",
            want_http_path: APP_CTX,
        },
        Case {
            name: "unclear then account info ok",
            first: ResponseTemplate::new(200).set_body_string(r#"{"statusCode":0}"#),
            second: Some(ResponseTemplate::new(200).set_body_string(
                r#"{"message":"success","data":{"user_id_str":"7000000000000000002","username":"fake_two","screen_name":"สอง"}}"#,
            )),
            want: Verdict::Ok,
            want_handle: "fake_two",
            want_http_path: ACCT_INFO,
        },
        Case {
            name: "unclear then session_expired",
            first: ResponseTemplate::new(200).set_body_string("{}"),
            second: Some(ResponseTemplate::new(200).set_body_string(
                r#"{"data":{"description":"session_expired"},"message":"error"}"#,
            )),
            want: Verdict::Expired,
            want_handle: "",
            want_http_path: ACCT_INFO,
        },
        Case {
            name: "unclear twice",
            first: ResponseTemplate::new(500),
            second: Some(ResponseTemplate::new(200).set_body_string("{}")),
            want: Verdict::Unknown,
            want_handle: "",
            want_http_path: APP_CTX,
        },
    ];
    for case in cases {
        let s = MockServer::start().await;
        mock_get(&s, APP_CTX, case.first).await;
        if let Some(r) = case.second {
            mock_get(&s, ACCT_INFO, r).await;
        }
        let c = CookieClient::for_loopback_tests(&s.uri());
        let got = c.fetch_profile("sessionid=fake", "", "").await.unwrap();
        assert_eq!(got.verdict, case.want, "{}", case.name);
        assert_eq!(
            got.profile.as_ref().map_or("", |p| p.handle.as_str()),
            case.want_handle,
            "{}",
            case.name
        );
        assert!(
            got.http.final_url.contains(case.want_http_path),
            "{}: {:?}",
            case.name,
            got.http
        );
    }

    // The first request failing is an error; the second failing is just "unknown".
    let c = CookieClient::for_loopback_tests("http://127.0.0.1:9");
    assert!(c.fetch_profile("sessionid=fake", "", "").await.is_err());
}

#[tokio::test]
async fn fetch_profile_keeps_2000_bytes_of_text() {
    let s = MockServer::start().await;
    mock_get(
        &s,
        APP_CTX,
        ResponseTemplate::new(401).set_body_string("x".repeat(5000)),
    )
    .await;
    let c = CookieClient::for_loopback_tests(&s.uri());
    let got = c.fetch_profile("sessionid=fake", "", "").await.unwrap();
    assert_eq!(got.http.body.len(), 2000);
    assert!(got.http.truncated);
}

#[test]
fn api_result_json_shape_matches_go() {
    let r = ApiResult {
        status: 200,
        final_url: "https://www.tiktok.com/x".into(),
        content_type: "application/json".into(),
        logged_out: false,
        body: "{}".into(),
        truncated: false,
        elapsed_ms: 12,
    };
    assert_eq!(
        serde_json::to_string(&r).unwrap(),
        r#"{"status":200,"finalUrl":"https://www.tiktok.com/x","contentType":"application/json","loggedOut":false,"body":"{}","truncated":false,"elapsedMs":12}"#
    );
}
