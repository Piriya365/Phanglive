//! A followed live, read back from its file: when each product sold, what was pinned then, what
//! the host said in the minutes before, and whether they were talking about that product.
//!
//! The verdict is from words only: the product's brand and model words (and a few Thai ways of
//! saying them) found in what was said in the [`BEFORE`] ms before the sale.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::ops::Range;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

/// What was said this long before a sale counts (ms).
pub const BEFORE: i64 = 3 * 60_000;
/// Sales this close together are one moment (ms).
const TOGETHER: i64 = 60_000;
/// Characters shown before and after the product's name in a [`Quote`].
const AROUND: (usize, usize) = (50, 90);
/// The live's running total is kept in pieces this long (ms).
const TREND: i64 = 5 * 60_000;
/// No numbers for longer than this: nobody watched (the app was closed, or it let go of the
/// live, as it does when nothing new came for as long).
const AWAY: i64 = super::QUIET_END.as_secs() as i64 * 1000;
/// Seen this close to the live's end (ms): what came later was bought after it.
const AT_END: i64 = 2 * 60_000;
/// Products' baht that add up to the live's this closely (they are rounded one by one) are all
/// of them.
const ROUNDING: f64 = 5.0;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub n: f64,
    pub gmv: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moment {
    pub at: i64,
    pub items: Vec<Item>,
    pub gmv: f64,
    /// The product pinned when it sold, if any.
    pub pinned: Option<String>,
    /// Sound was turned into text for that stretch.
    pub heard: bool,
    /// What the host did in [`BEFORE`] with every product in `items`: `said` (spoke of it),
    /// `pinned` (only pinned it), `own` (neither: bought on their own), `unknown`. What sold in
    /// the same minute for another reason is a moment of its own.
    pub verdict: &'static str,
    /// What was said in [`BEFORE`]. Long: the page asks for it on its own ([`said_before`]).
    #[serde(skip)]
    pub said: String,
    /// There is such a text.
    pub spoken: bool,
    /// The part of it where the host named what sold.
    pub quote: Option<Quote>,
    /// Who was on camera when it sold (names, from `hosts.rs`; empty if not known).
    pub hosts: Vec<String>,
}

/// The words around where the host named a product before it sold.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Quote {
    /// The product named (its id).
    pub of: String,
    pub before: String,
    pub word: String,
    pub after: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSales {
    pub file: String,
    pub handle: String,
    pub room: String,
    pub from: i64,
    pub to: i64,
    pub ended: bool,
    /// GMV and items sold while the app watched.
    pub gmv: f64,
    pub items: f64,
    /// Minutes of sound turned into text.
    pub heard_minutes: f64,
    /// Sound kept for later that is not text yet (filled in by the command, not from the file).
    pub waiting_minutes: f64,
    pub speech_off: Option<String>,
    pub moments: Vec<Moment>,
    /// The whole live's GMV as Partner Center showed it last, and when the app began to watch
    /// (sales before that are in it, not in `moments`).
    pub gmv_live: f64,
    pub gmv_at_start: f64,
    pub watched_from: i64,
    /// How much the live's GMV rose (baht), by the [`TREND`] it was seen in (its start); only
    /// while the app watched, whatever sold.
    pub trend: Vec<(i64, f64)>,
    /// When the app did not watch in between (longer than [`AWAY`]), from and to: what sold then
    /// is in `gmv_live` and not in `trend`.
    pub away: Vec<(i64, i64)>,
    /// Viewers on the last look, and the most seen.
    pub viewers: f64,
    pub peak_viewers: f64,
    /// Every product pinned in the live, longest pinned first.
    pub pinned: Vec<PinSum>,
    /// The live read again after it was over, the last time, and when that is done next (the
    /// latter filled in by the command, not from the file).
    pub later: Option<Later>,
    pub again_at: Option<i64>,
    /// For the cloud (`share.rs`), not the page: every pin, and the GMV and viewers at the end of
    /// each minute.
    #[serde(skip)]
    pub pins: Vec<Pin>,
    #[serde(skip)]
    pub minutes: Vec<(i64, f64, f64)>,
}

/// What Partner Center showed after the live: TikTok also counts what is bought later from a
/// link opened in the live. It is all in `gmv_live`.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Later {
    /// When it was read, and when the live was over.
    pub at: i64,
    pub over: i64,
    /// Baht bought after the live. 0 also if nobody watched as it ended: some of what came since
    /// the last look was then sold during the live.
    pub gmv: f64,
    /// How many pieces (0: not known), and which, if what each product had sold by the end of
    /// the live is known.
    pub n: f64,
    pub items: Vec<Item>,
    /// All that was bought from the live, by product.
    pub products: Vec<Item>,
}

/// One product's pins over a live.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinSum {
    pub id: String,
    pub name: String,
    pub times: u32,
    pub minutes: f64,
    /// Sold while it was pinned (seen by the app).
    pub sold_n: f64,
    pub sold_gmv: f64,
    /// It was pinned for some time while the app watched: that it did not sell means something.
    pub watched: bool,
}

struct Said {
    at: i64,
    to: i64,
    words: Vec<(i64, String)>,
    text: String,
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub at: i64,
    pub end: Option<i64>,
    pub id: String,
    pub name: String,
}

fn f(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}
fn i(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}
fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// `[[id, name, pieces, baht], …]`
fn items(v: &Value, k: &str) -> Option<Vec<Item>> {
    let of = |x: &Value| {
        Some(Item {
            id: x.get(0)?.as_str()?.to_string(),
            name: x.get(1)?.as_str()?.to_string(),
            n: x.get(2)?.as_f64()?,
            gmv: x.get(3)?.as_f64()?,
        })
    };
    Some(v.get(k)?.as_array()?.iter().filter_map(of).collect())
}

/// What the products had sold at the last look: all together (pieces, baht), and each, if the
/// file says what each had at the first.
#[derive(Default)]
struct Counted {
    n: f64,
    gmv: f64,
    each: Option<HashMap<String, (f64, f64)>>,
}

impl Counted {
    fn add(&mut self, it: &Item) {
        self.n += it.n;
        self.gmv += it.gmv;
        if let Some(each) = &mut self.each {
            let e = each.entry(it.id.clone()).or_default();
            e.0 += it.n;
            e.1 += it.gmv;
        }
    }
}

/// What of `l`, the live read again when all of it had sold `all` baht, was bought after it.
/// `before`: its GMV at the last look during it, and when that was.
fn bought_after(mut l: Later, all: f64, before: Option<(f64, i64)>, had: &Counted) -> Later {
    let Some((gmv, _)) = before.filter(|(g, at)| all > *g && *at >= l.over - AT_END) else {
        return l;
    };
    l.gmv = all - gmv;
    // Pieces only if both lists are whole: then they add up to the live's baht.
    let (n, sum) = l
        .products
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p.n, a.1 + p.gmv));
    if (sum - all).abs() > ROUNDING || (had.gmv - gmv).abs() > ROUNDING {
        return l;
    }
    l.n = (n - had.n).max(0.0);
    if let Some(each) = &had.each {
        l.items = l
            .products
            .iter()
            .filter_map(|p| {
                let (n, gmv) = each.get(&p.id).copied().unwrap_or_default();
                (p.n > n).then(|| Item {
                    n: p.n - n,
                    gmv: (p.gmv - gmv).max(0.0),
                    ..p.clone()
                })
            })
            .collect();
    }
    l
}

/// Thai ways hosts say brand names → the Latin the product names use.
const SAYS: &[(&str, &str)] = &[
    ("ไอโฟน", "iphone"),
    ("ไอแพด", "ipad"),
    ("แมคบุ๊ก", "macbook"),
    ("แม็คบุ๊ก", "macbook"),
    ("แอร์พอด", "airpods"),
    ("แอปเปิ้ลวอช", "applewatch"),
    ("ซัมซุง", "samsung"),
    ("กาแล็กซี่", "galaxy"),
    ("โพโค่", "poco"),
    ("โปโก้", "poco"),
    ("เรียลมี", "realme"),
    ("ออเนอร์", "honor"),
    ("อินฟินิกซ์", "infinix"),
    ("ออปโป้", "oppo"),
    ("วีโว่", "vivo"),
    ("เสียวหมี่", "xiaomi"),
    ("โปรแม็กซ์", "promax"),
    ("โปรแม็ก", "promax"),
    ("แอร์", "air"),
    ("โปร", "pro"),
    ("แม็กซ์", "max"),
];

/// Lower case, no spaces, brand words in Latin.
pub fn plain(text: &str) -> String {
    plain_at(text).0
}

/// [`plain`], and where each of its characters came from: its place in the result, and the bytes
/// of `text` it stands for.
fn plain_at(text: &str) -> (String, Vec<(usize, usize, usize)>) {
    let mut v: Vec<(char, usize, usize)> = text
        .char_indices()
        .filter(|(_, c)| !c.is_whitespace())
        .flat_map(|(i, c)| c.to_lowercase().map(move |l| (l, i, i + c.len_utf8())))
        .collect();
    for (th, en) in SAYS {
        let th: Vec<char> = th.chars().collect();
        let mut out = Vec::with_capacity(v.len());
        let mut k = 0;
        while k < v.len() {
            let here = &v[k..];
            if here.len() >= th.len() && here.iter().zip(&th).all(|(a, b)| a.0 == *b) {
                let (from, to) = (here[0].1, here[th.len() - 1].2);
                out.extend(en.chars().map(|c| (c, from, to)));
                k += th.len();
            } else {
                out.push(v[k]);
                k += 1;
            }
        }
        v = out;
    }
    let mut t = String::with_capacity(v.len());
    let mut at = Vec::with_capacity(v.len());
    for (c, from, to) in v {
        at.push((t.len(), from, to));
        t.push(c);
    }
    (t, at)
}

/// Words of a product name that tell it apart: its first Latin/number words, without sizes and
/// shop words ("พร้อมส่ง", "128GB", "Wi-Fi").
pub fn key_words(name: &str) -> Vec<String> {
    const SKIP: &[&str] = &[
        "wi", "fi", "new", "gb", "tb", "mah", "hz", "usb", "c", "and", "the",
    ];
    let mut out: Vec<String> = Vec::new();
    for w in name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let w = w.to_ascii_lowercase();
        let size = w.ends_with("gb")
            || w.ends_with("tb")
            || w.ends_with("mah")
            || w.ends_with("hz")
            || w.ends_with("mp");
        if SKIP.contains(&w.as_str()) || size || w.len() > 12 {
            continue;
        }
        // "8+256" style memory sizes: plain numbers of three or more digits.
        if w.len() >= 3 && w.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if !out.contains(&w) {
            out.push(w);
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

/// The host spoke of this product (see [`mention`]).
#[cfg(test)]
pub fn spoke_of(name: &str, said_plain: &str) -> bool {
    mention(name, said_plain).is_some()
}

/// Where in `said_plain` the host named this product: its first key word (the brand or line,
/// "ipad") was said, and not as another model ("iphone15" for an iPhone 18). Hosts say "iPad" or
/// "ไอแพด แอร์" far more often than the whole name, so the line alone counts (tried on a real live,
/// 2026-12-21). Of several places, the one with the most of the name, the last of those.
fn mention(name: &str, said_plain: &str) -> Option<Range<usize>> {
    let keys = key_words(name);
    let Some(first) = keys.first() else {
        // A Thai name ("ฟิล์มกระจก กันรอย"): its first word.
        let w = plain(&short_name(name));
        return (w.chars().count() >= 2)
            .then(|| said_plain.rfind(w.as_str()))
            .flatten()
            .map(|a| a..a + w.len());
    };
    let number = |w: &str| w.bytes().all(|b| b.is_ascii_digit());
    // The model said without the brand: "แอร์ 8" for an iPad Air 8, "18 โปรแม็กซ์" for an
    // iPhone 18 Pro Max (its other key words, one after another, with a number among them).
    let model: String = keys[1..].concat();
    let by_model = (keys.len() >= 3 && keys[1..].iter().any(|k| number(k)))
        .then(|| said_plain.rfind(model.as_str()))
        .flatten()
        .map(|a| a..a + model.len());
    let numbers: Vec<&str> = keys
        .iter()
        .map(String::as_str)
        .filter(|k| number(k))
        .collect();
    let by_line = said_plain
        .match_indices(first.as_str())
        .filter(|(at, w)| {
            let after = &said_plain[at + w.len()..];
            let n: String = after.chars().take_while(char::is_ascii_digit).collect();
            n.is_empty() || numbers.is_empty() || numbers.contains(&n.as_str())
        })
        .map(|(at, w)| {
            // With the model words right after it ("iPad Air 8").
            let end = keys[1..].iter().fold(at + w.len(), |end, k| {
                if said_plain[end..].starts_with(k.as_str()) {
                    end + k.len()
                } else {
                    end
                }
            });
            at..end
        });
    by_line.chain(by_model).max_by_key(|r| (r.len(), r.start))
}

/// Thai vowels and signs that belong to the letter before them: a text is not cut in front of one.
fn rides(c: char) -> bool {
    matches!(c, '\u{e30}'..='\u{e3a}' | '\u{e45}' | '\u{e47}'..='\u{e4e}')
}

/// The nearest place at or before `at` where a text can be cut: not in front of a letter that
/// [`rides`], nor behind a vowel written before its letter.
fn cut(v: &[char], mut at: usize) -> usize {
    while at > 0 && v.get(at).is_some_and(|c| rides(*c)) {
        at -= 1;
    }
    if at > 0 && matches!(v[at - 1], '\u{e40}'..='\u{e44}') {
        at -= 1;
    }
    at
}

/// The last `most` characters of `t`, from a space if one is near.
fn tail(t: &str, most: usize) -> String {
    let v: Vec<char> = t.chars().collect();
    if v.len() <= most {
        return t.trim_start().to_string();
    }
    let from = v.len() - most;
    let at = (from..from + most / 3)
        .find(|&i| v[i].is_whitespace())
        .map_or_else(|| cut(&v, from), |i| i + 1);
    format!("…{}", v[at..].iter().collect::<String>())
}

/// The first `most` characters of `t`, up to a space if one is near.
fn head(t: &str, most: usize) -> String {
    let v: Vec<char> = t.chars().collect();
    if v.len() <= most {
        return t.trim_end().to_string();
    }
    let to = (most - most / 3..most)
        .rev()
        .find(|&i| v[i].is_whitespace())
        .unwrap_or_else(|| cut(&v, most));
    format!("{}…", v[..to].iter().collect::<String>())
}

/// The words of `text` around `hit`, a place in its [`plain_at`] (`at`).
fn quote(of: &str, text: &str, at: &[(usize, usize, usize)], hit: &Range<usize>) -> Option<Quote> {
    let from = at.iter().find(|x| x.0 >= hit.start)?.1;
    let to = at.iter().rev().find(|x| x.0 < hit.end)?.2;
    Some(Quote {
        of: of.into(),
        before: tail(text.get(..from)?, AROUND.0),
        word: text.get(from..to)?.to_string(),
        after: head(text.get(to..)?, AROUND.1),
    })
}

/// Whether [`spoke_of`] can tell for this name (it has words to look for).
fn can_tell(name: &str) -> bool {
    !key_words(name).is_empty() || plain(&short_name(name)).chars().count() >= 2
}

/// Reads one live's file.
/// `fixes`: words the recognizer gets wrong, put right before matching and showing.
pub fn read(path: &Path, fixes: &[super::Fix]) -> Option<LiveSales> {
    let text = fs::read_to_string(path).ok()?;
    let mut out = LiveSales {
        file: path.file_stem()?.to_string_lossy().into_owned(),
        ..LiveSales::default()
    };
    let mut sold: Vec<(i64, Item)> = Vec::new();
    let mut pins: Vec<Pin> = Vec::new();
    let mut said: Vec<Said> = Vec::new();
    let mut trend: BTreeMap<i64, f64> = BTreeMap::new();
    // When an `end` was written: numbers after it mean the live went on (it was taken for
    // over, then seen again).
    let mut ended_at: Option<i64> = None;
    // When numbers last came (a pin has the time it began instead), the live's GMV then, and
    // whether nobody watched between that GMV and the next.
    let mut watched_at: Option<i64> = None;
    let mut gmv: Option<f64> = None;
    let mut away = false;
    let mut had = Counted::default();
    let mut later: Option<(Later, f64)> = None;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let at = i(&v, "at");
        let kind = v.get("k").and_then(Value::as_str).unwrap_or("");
        // An `end` is written when it is noticed, minutes after the live was over, and `later`
        // hours after it.
        if at > out.to && !matches!(kind, "end" | "later") {
            out.to = at;
        }
        if matches!(kind, "core" | "sold" | "show" | "base") {
            if let Some(last) = watched_at.filter(|last| at - last > AWAY) {
                out.away.push((last, at));
                away = true;
            }
            watched_at = watched_at.max(Some(at));
        }
        if matches!(kind, "core" | "sold" | "pin" | "show" | "base")
            && ended_at.is_some_and(|e| at > e)
        {
            ended_at = None;
            out.ended = false;
        }
        match kind {
            "live" => {
                out.handle = s(&v, "handle");
                out.room = s(&v, "room");
                out.from = match i(&v, "start") {
                    0 => at,
                    st => st,
                };
            }
            "sold" | "had" => {
                let it = Item {
                    id: s(&v, "id"),
                    name: s(&v, "name"),
                    n: f(&v, "n"),
                    gmv: f(&v, "gmv"),
                };
                had.add(&it);
                if kind == "sold" {
                    sold.push((at, it));
                }
            }
            "pin" => {
                let (id, end) = (s(&v, "id"), v.get("end").and_then(Value::as_i64));
                // Written twice (the app was open twice): one pin, or the other never ends.
                match pins.iter_mut().find(|p| p.id == id && p.at == at) {
                    Some(p) => p.end = p.end.or(end),
                    None => pins.push(Pin {
                        at,
                        end,
                        id,
                        name: s(&v, "name"),
                    }),
                }
            }
            "unpin" => {
                let (id, start) = (s(&v, "id"), i(&v, "start"));
                if let Some(p) = pins.iter_mut().find(|p| p.id == id && p.at == start) {
                    p.end = Some(at);
                }
            }
            "said" if v.get("text").is_some() => {
                let words = v
                    .get("w")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|w| {
                                Some((w.get(0)?.as_i64()?, w.get(1)?.as_str()?.to_string()))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                said.push(Said {
                    at,
                    to: i(&v, "to"),
                    words,
                    text: s(&v, "text"),
                });
            }
            "core" => {
                // Nothing after something is an answer that came empty.
                let now = v.get("gmv").and_then(Value::as_f64);
                if let Some(g) = now.filter(|g| *g > 0.0 || out.gmv_live == 0.0) {
                    match gmv {
                        None => out.gmv_at_start = g,
                        // Sold at some time in between, and nobody knows when.
                        Some(_) if away => {}
                        Some(before) if g != before => {
                            *trend.entry(at - at.rem_euclid(TREND)).or_default() += g - before;
                        }
                        Some(_) => {}
                    }
                    gmv = Some(g);
                    away = false;
                    out.gmv_live = g;
                    // On air after all: what it shows now is newer.
                    later = None;
                }
                if v.get("viewers").is_some_and(|x| !x.is_null()) {
                    out.viewers = f(&v, "viewers");
                    out.peak_viewers = out.peak_viewers.max(out.viewers);
                }
                let minute = (at - at.rem_euclid(60_000), out.gmv_live, out.viewers);
                match out.minutes.last_mut() {
                    Some(m) if m.0 == minute.0 => *m = minute,
                    _ => out.minutes.push(minute),
                }
            }
            "base" => {
                if out.watched_from == 0 {
                    out.watched_from = at;
                }
                had = Counted {
                    n: f(&v, "sales"),
                    gmv: f(&v, "gmv"),
                    each: items(&v, "had")
                        .map(|a| a.into_iter().map(|x| (x.id, (x.n, x.gmv))).collect()),
                };
            }
            // `ok` again: what was missing came during the live.
            "speech" => {
                out.speech_off = (v.get("ok") == Some(&Value::Bool(false))).then(|| s(&v, "why"));
            }
            "end" => {
                out.ended = true;
                ended_at = Some(at);
                // The last look, if nothing was new in it.
                watched_at = watched_at.max(Some(i(&v, "seen")).filter(|t| *t > 0));
            }
            "later" => {
                let l = Later {
                    at,
                    over: i(&v, "over"),
                    products: items(&v, "products").unwrap_or_default(),
                    ..Later::default()
                };
                later = Some((l, f(&v, "gmv")));
            }
            _ => {}
        }
    }
    if let Some((l, all)) = later {
        out.later = Some(bought_after(l, all, gmv.zip(watched_at), &had));
        if all > 0.0 {
            out.gmv_live = all;
        }
    }
    sold.sort_by_key(|x| x.0);
    pins.sort_by_key(|p| p.at);
    // Sound kept for later, or tried again, became text after what was said later (and twice, if
    // the app stopped just then).
    said.sort_by_key(|sd| sd.at);
    said.dedup_by_key(|sd| sd.at);
    out.heard_minutes = said
        .iter()
        .map(|sd| (sd.to - sd.at) as f64 / 60_000.0)
        .sum();
    out.trend = trend.into_iter().collect();
    out.pinned = pin_sums(&pins, &sold, &out);
    // What sold within a minute.
    let mut together: Vec<(i64, Vec<Item>)> = Vec::new();
    for (at, item) in sold {
        out.gmv += item.gmv;
        out.items += item.n;
        match together.last_mut() {
            // The same product again: one line.
            Some((first, items)) if at - *first <= TOGETHER => {
                match items.iter_mut().find(|x| x.id == item.id) {
                    Some(x) => {
                        x.n += item.n;
                        x.gmv += item.gmv;
                    }
                    None => items.push(item),
                }
            }
            _ => together.push((at, vec![item])),
        }
    }
    for (sold_at, items) in together {
        let from = sold_at - BEFORE;
        let pinned = pins
            .iter()
            .rev()
            .find(|p| p.at <= sold_at && p.end.is_none_or(|e| e >= sold_at))
            .map(|p| p.name.clone());
        let was_pinned = |id: &str| {
            pins.iter()
                .any(|p| p.id == id && p.at <= sold_at && p.end.is_none_or(|e| e >= from))
        };
        // Whole pieces as the recognizer wrote them; only a piece across the edge is cut, by its
        // words' times.
        let mut parts: Vec<String> = Vec::new();
        let mut heard_ms = 0;
        for sd in said.iter().filter(|sd| sd.to >= from && sd.at <= sold_at) {
            heard_ms += (sd.to.min(sold_at) - sd.at.max(from)).max(0);
            if sd.words.is_empty() || (sd.at >= from && sd.to <= sold_at) {
                parts.push(sd.text.trim().to_string());
            } else {
                let ws: Vec<&str> = sd
                    .words
                    .iter()
                    .filter(|(t, _)| *t >= from && *t <= sold_at)
                    .map(|(_, w)| w.as_str())
                    .collect();
                parts.push(join_words(&ws));
            }
        }
        parts.retain(|p| !p.is_empty());
        let text = fix_words(&parts.join(" "), fixes);
        // Listened to for at least half of the stretch: "not spoken of" means something.
        let heard = heard_ms * 2 >= BEFORE;
        let (p, at) = plain_at(&text);
        // Each product for itself: what was said of one is no reason for another.
        let reasons: Vec<(&'static str, Item)> = items
            .into_iter()
            .map(|it| {
                let verdict = if mention(&it.name, &p).is_some() {
                    "said"
                } else if was_pinned(&it.id) {
                    "pinned"
                } else if heard && can_tell(&it.name) {
                    "own"
                } else {
                    "unknown"
                };
                (verdict, it)
            })
            .collect();
        for verdict in ["said", "pinned", "own", "unknown"] {
            let of: Vec<Item> = reasons
                .iter()
                .filter(|x| x.0 == verdict)
                .map(|x| x.1.clone())
                .collect();
            // The dearest, if the host named several.
            let Some(top) = of.iter().max_by(|a, b| a.gmv.total_cmp(&b.gmv)) else {
                continue;
            };
            out.moments.push(Moment {
                at: sold_at,
                gmv: of.iter().map(|it| it.gmv).sum(),
                pinned: pinned.clone(),
                heard,
                verdict,
                spoken: !text.is_empty(),
                quote: mention(&top.name, &p).and_then(|hit| quote(&top.id, &text, &at, &hit)),
                said: text.clone(),
                items: of,
                ..Moment::default()
            });
        }
    }
    out.pins = pins;
    Some(out)
}

/// The seller's fixes put in, longest first (so "สีสเปค" goes before "สเปค").
pub fn fix_words(text: &str, fixes: &[super::Fix]) -> String {
    let mut fx: Vec<&super::Fix> = fixes.iter().filter(|f| !f.from.is_empty()).collect();
    fx.sort_by_key(|f| std::cmp::Reverse(f.from.chars().count()));
    // In one go, so a fix's own result is not changed by another fix.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while let Some(c) = rest.chars().next() {
        for f in &fx {
            if let Some(after) = rest.strip_prefix(f.from.as_str()) {
                out.push_str(&f.to);
                rest = after;
                continue 'outer;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// What to give the recognizer for a live: the short names of its products (pinned, shown or
/// sold), most recent first, then the seller's words; at most `max`.
pub fn hints_of(path: &Path, words: &[String], max: usize) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in fs::read_to_string(path).unwrap_or_default().lines().rev() {
        if !line.contains("\"name\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if !matches!(
            v.get("k").and_then(Value::as_str),
            Some("pin" | "show" | "sold")
        ) {
            continue;
        }
        let short = short_name(&s(&v, "name"));
        if !short.is_empty() && !names.contains(&short) {
            names.push(short);
        }
        if names.len() >= max {
            break;
        }
    }
    let room = max.saturating_sub(words.len()).min(names.len());
    let mut out: Vec<String> = names.into_iter().take(room).collect();
    for w in words {
        if out.len() < max && !out.contains(w) {
            out.push(w.clone());
        }
    }
    out
}

/// A product name as said: its first Latin words ("iPad Air 8", "Apple Watch SERIES"), without
/// sizes ("(256GB,512GB)", "128GB") or shop marks (`**พร้อมส่ง**`, `【TIS】`); a Thai name's first word, if short.
fn short_name(name: &str) -> String {
    let mut n = name.to_string();
    for (a, b) in [("**", "**"), ("【", "】"), ("[", "]")] {
        while let Some(i) = n.find(a) {
            let Some(j) = n[i + a.len()..].find(b) else {
                break;
            };
            n.replace_range(i..i + a.len() + j + b.len(), " ");
        }
    }
    let latin: Vec<&str> = n
        .split_whitespace()
        .take_while(|w| w.chars().all(|c| c.is_ascii() || c == '\u{2011}'))
        .filter(|w| !w.starts_with('(') && !w.to_ascii_lowercase().ends_with("gb"))
        .take(3)
        .collect();
    if latin
        .iter()
        .any(|w| w.chars().any(|c| c.is_ascii_alphabetic()))
    {
        return latin.join(" ");
    }
    // Shop words say nothing of which product it is.
    const SHOP: &[&str] = &[
        "พร้อมส่ง",
        "ใหม่",
        "ของแท้",
        "แท้",
        "ส่งฟรี",
        "ลดราคา",
        "โปร",
        "ขายดี",
        "ราคาพิเศษ",
    ];
    match n.split_whitespace().find(|w| !SHOP.contains(w)) {
        Some(w) if w.chars().count() <= 20 => w.to_string(),
        _ => String::new(),
    }
}

/// Words back into text: Thai is written without spaces, so a space goes only between two
/// words that end and start with a Latin letter or digit ("iPad" "Air", "8" "M4"), and not
/// between digits (a number the recognizer split: "3" "0,00" "1").
fn join_words(words: &[&str]) -> String {
    let mut out = String::new();
    for w in words {
        let w = w.trim();
        if w.is_empty() {
            continue;
        }
        let (a, b) = (out.chars().last(), w.chars().next());
        let gap = a.is_some_and(|c| c.is_ascii_alphanumeric())
            && b.is_some_and(|c| c.is_ascii_alphanumeric())
            && !(a.is_some_and(|c| c.is_ascii_digit()) && b.is_some_and(|c| c.is_ascii_digit()));
        if gap {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// Each pinned product: how often, how long (a pin still on counts up to `now`), and what of it
/// sold while it was pinned.
fn pin_sums(pins: &[Pin], sold: &[(i64, Item)], live: &LiveSales) -> Vec<PinSum> {
    let watched = |from: i64, to: i64| {
        live.watched_from > 0
            && to > live.watched_from
            && !live.away.iter().any(|(a, z)| from >= *a && to <= *z)
    };
    let mut out: Vec<PinSum> = Vec::new();
    for p in pins {
        let end = p.end.unwrap_or(live.to).max(p.at);
        let i = match out.iter().position(|s| s.id == p.id) {
            Some(i) => i,
            None => {
                out.push(PinSum {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    ..PinSum::default()
                });
                out.len() - 1
            }
        };
        let s = &mut out[i];
        s.times += 1;
        s.minutes += (end - p.at) as f64 / 60_000.0;
        s.watched |= watched(p.at, end);
        for (_, it) in sold
            .iter()
            .filter(|(at, it)| it.id == p.id && *at >= p.at && *at <= end)
        {
            s.sold_n += it.n;
            s.sold_gmv += it.gmv;
        }
    }
    out.sort_by(|a, b| b.minutes.total_cmp(&a.minutes));
    out
}

/// A live file read last, while it stays the same (its length and time, and the same fixes).
struct Kept {
    len: u64,
    modified: Option<std::time::SystemTime>,
    fixes: u64,
    sales: LiveSales,
}

static READ: std::sync::Mutex<Option<std::collections::HashMap<std::path::PathBuf, Kept>>> =
    std::sync::Mutex::new(None);

fn fixes_key(fixes: &[super::Fix]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in fixes {
        f.from.hash(&mut h);
        f.to.hash(&mut h);
    }
    h.finish()
}

/// What was said before the sale at `at` in `handle`'s live in `room`.
pub fn said_before(data_dir: &Path, handle: &str, room: &str, at: i64) -> Option<String> {
    let fixes = super::Settings::load(data_dir).fixes();
    let file = files_of(data_dir, handle)
        .into_iter()
        .find(|p| of_room(p, room))?;
    let m = read(&file, &fixes)?.moments;
    m.into_iter().find(|m| m.at == at).map(|m| m.said)
}

/// Whether this is the file of the live in `room` (`<handle>-<room>.jsonl`).
fn of_room(file: &Path, room: &str) -> bool {
    file.file_stem()
        .and_then(|s| s.to_str()?.rsplit_once('-'))
        .is_some_and(|(_, r)| r == room)
}

/// [`read`], again only if the file changed since; without the long texts.
pub fn read_kept(path: &Path, fixes: &[super::Fix]) -> Option<LiveSales> {
    let meta = fs::metadata(path).ok()?;
    let (len, modified, fk) = (meta.len(), meta.modified().ok(), fixes_key(fixes));
    {
        let mut all = READ.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = all.get_or_insert_with(Default::default).get(path)
            && k.len == len
            && k.modified == modified
            && k.fixes == fk
        {
            return Some(k.sales.clone());
        }
    }
    let mut sales = read(path, fixes)?;
    for m in &mut sales.moments {
        m.said = String::new();
    }
    (sales.pins, sales.minutes) = Default::default();
    let mut all = READ.lock().unwrap_or_else(|e| e.into_inner());
    all.get_or_insert_with(Default::default).insert(
        path.to_path_buf(),
        Kept {
            len,
            modified,
            fixes: fk,
            sales: sales.clone(),
        },
    );
    Some(sales)
}

/// The files of `handle`'s lives, newest (last written) first.
fn files_of(data_dir: &Path, handle: &str) -> Vec<std::path::PathBuf> {
    let dir = data_dir.join(super::DIR);
    let prefix = format!(
        "{}-",
        super::live_file(data_dir, handle, "")
            .file_stem()
            .map(|s| s.to_string_lossy().trim_end_matches('-').to_string())
            .unwrap_or_default()
    );
    let mut files: Vec<(Option<std::time::SystemTime>, std::path::PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(&prefix)
                && n.ends_with(".jsonl")
                && n[prefix.len()..n.len() - 6]
                    .bytes()
                    .all(|b| b.is_ascii_digit())
        })
        .map(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.path()))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.into_iter().map(|(_, p)| p).collect()
}

/// The newest `limit` followed lives of `handle` kept here, newest first, and whether there
/// are more.
pub fn of_channel(data_dir: &Path, handle: &str, limit: usize) -> (Vec<LiveSales>, bool) {
    let fixes = super::Settings::load(data_dir).fixes();
    let files = files_of(data_dir, handle);
    let more = files.len() > limit;
    let mut out: Vec<LiveSales> = files
        .iter()
        .take(limit)
        .filter_map(|p| read_kept(p, &fixes))
        .collect();
    out.sort_by_key(|l| std::cmp::Reverse(l.from));
    (out, more)
}

/// Deletes `handle`'s lives, or only the one in `room`, and the sound kept of them. How many lives.
pub fn forget(data_dir: &Path, handle: &str, room: Option<&str>) -> usize {
    let mut files = files_of(data_dir, handle);
    files.retain(|p| room.is_none_or(|r| of_room(p, r)));
    let stems: Vec<String> = files
        .iter()
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    let mut n = 0;
    for p in &files {
        if fs::remove_file(p).is_ok() {
            n += 1;
        }
    }
    let audio = data_dir.join(super::DIR).join("audio");
    for e in fs::read_dir(audio).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if stems.iter().any(|s| name.starts_with(&format!("{s}~"))) {
            let _ = fs::remove_file(e.path());
        }
    }
    if let Some(all) = READ.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.retain(|p, _| !files.contains(p));
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `PHANG_SALES_FILE=<a live's .jsonl> cargo test -p phang-desktop --lib read_a_real_file -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn read_a_real_file() {
        let p = std::env::var("PHANG_SALES_FILE").expect("PHANG_SALES_FILE");
        let fixes = super::super::Settings::default().fixes();
        let l = read(Path::new(&p), &fixes).expect("readable");
        println!("{}", serde_json::to_string_pretty(&l).unwrap());
    }

    #[test]
    fn fixes_and_hints() {
        let fx = |a: &str, b: &str| super::super::Fix {
            from: a.into(),
            to: b.into(),
        };
        let fixes = [
            fx("สเปค", "สเปก"),
            fx("สีสเปค", "สีสเปซเกรย์"),
            fx("เฮเด", "ไฮเดย์"),
        ];
        assert_eq!(
            fix_words("เหลือสีสเปคกับสีม่วง เฮเด 25 มกรา สเปคดี", &fixes),
            "เหลือสีสเปซเกรย์กับสีม่วง ไฮเดย์ 25 มกรา สเปกดี"
        );
        assert_eq!(fix_words("ไม่มีอะไรผิด", &[]), "ไม่มีอะไรผิด");
        assert_eq!(
            short_name("iPad Air 8 M4 11 นิ้ว Wi‑Fi 128GB แท็บเล็ต"),
            "iPad Air 8"
        );
        assert_eq!(
            short_name("**พร้อมส่ง** Apple Watch SERIES 12 GPS สายยาง"),
            "Apple Watch SERIES"
        );
        assert_eq!(
            short_name("【TIS】UGREEN GaN 45W Fast Charger"),
            "UGREEN GaN 45W"
        );
        assert_eq!(short_name("ฟิล์มกระจก กันรอย"), "ฟิล์มกระจก");
        assert_eq!(short_name("พร้อมส่ง ฟิล์มกระจก กันรอย"), "ฟิล์มกระจก");
        assert!(spoke_of(
            "พร้อมส่ง ฟิล์มกระจก กันรอย",
            &plain("เอาฟิล์มกระจกไปด้วย")
        ));
        assert!(!spoke_of("พร้อมส่ง ฟิล์มกระจก กันรอย", &plain("พร้อมส่งทุกตัว")));
        let dir = std::env::temp_dir().join(format!("phang-hints-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.jsonl");
        fs::write(
            &p,
            [
                r#"{"k":"pin","at":1,"id":"1","name":"iPad Air 8 M4 11 นิ้ว"}"#,
                r#"{"k":"core","at":2,"gmv":1}"#,
                r#"{"k":"sold","at":3,"id":"2","n":1,"gmv":5,"name":"iPhone 17 (256GB,512GB) โทรศัพท์"}"#,
                r#"{"k":"show","at":4,"id":"1","name":"iPad Air 8 M4 11 นิ้ว"}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        let words = vec!["สเปซเกรย์".to_string()];
        assert_eq!(
            hints_of(&p, &words, 10),
            ["iPad Air 8", "iPhone 17", "สเปซเกรย์"]
        );
        assert_eq!(hints_of(&p, &words, 2), ["iPad Air 8", "สเปซเกรย์"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn words_join_like_the_text() {
        assert_eq!(
            join_words(&["ได้", "เจ็ด", "เครื่อง", "สุดท้าย"]),
            "ได้เจ็ดเครื่องสุดท้าย"
        );
        assert_eq!(join_words(&["3", "0,00", "1"]), "30,001");
        assert_eq!(
            join_words(&["ไอแพด", "iPad", "Air", "8", "M4"]),
            "ไอแพดiPad Air 8 M4"
        );
    }

    #[test]
    fn key_words_of_real_names() {
        assert_eq!(
            key_words("**พร้อมส่ง** iPhone 18 Promax (256GB,512GB,1TB,2TB) โทรศัพท์มือถือ"),
            ["iphone", "18", "promax"]
        );
        assert_eq!(
            key_words("iPad Air 8 M4 11 นิ้ว Wi‑Fi 128GB"),
            ["ipad", "air", "8"]
        );
        assert_eq!(
            key_words("POCO X8 PRO  8+256/8+512/12+512 ชิปเซ็ต"),
            ["poco", "x8", "pro"]
        );
        assert!(key_words("ลำโพงบลูทูธ").is_empty());
    }

    #[test]
    fn spoke_of_reads_thai_brand_words() {
        let said = plain("ตอนนี้ไอแพด แอร์ 8 เหลือแค่สองหมื่นแปด กดเลย");
        assert!(spoke_of("iPad Air 8 M4 11 นิ้ว", &said));
        assert!(!spoke_of("POCO X8 PRO 8+256", &said));
        // The brand alone, with the wrong model, is not enough.
        assert!(!spoke_of("iPhone 18 Promax", &plain("ไอโฟน 15 ธรรมดา")));
        assert!(spoke_of(
            "iPhone 18 Promax",
            &plain("iPhone 18 Pro Max ราคา 49,900")
        ));
        // Heard on a real live: the line alone.
        assert!(spoke_of(
            "iPad Air 8 M4 11 นิ้ว",
            &plain("น้อง ใช้ iPad อยู่ ค่ะ แต่จะ เปลี่ยน")
        ));
        assert!(spoke_of(
            "iPhone 18 Promax",
            &plain("ไอโฟน 15 กับ ไอโฟน 18 ต่างกัน")
        ));
    }

    #[test]
    fn a_pin_written_twice_is_one_and_ends() {
        let dir = std::env::temp_dir().join(format!("phang-pins-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("shop-1.jsonl");
        let pin = r#"{"k":"pin","at":1000000,"end":null,"id":"a","name":"iPad"}"#;
        let lines = [
            r#"{"k":"base","at":1000000,"gmv":0}"#,
            pin,
            pin,
            r#"{"k":"unpin","at":1060000,"id":"a","start":1000000}"#,
            r#"{"k":"core","at":1600000,"gmv":0}"#,
        ];
        fs::write(&p, lines.join("\n")).unwrap();
        let l = read(&p, &[]).unwrap();
        assert_eq!(l.pinned.len(), 1);
        assert_eq!((l.pinned[0].times, l.pinned[0].minutes), (1, 1.0));
        let _ = fs::remove_dir_all(&dir);
    }

    /// A live's file: its lines, then what `more` adds.
    fn later_file(name: &str, base: &str, more: &[&str]) -> Option<LiveSales> {
        let dir = std::env::temp_dir().join(format!("phang-later-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("shop-1.jsonl");
        let mut lines = vec![
            r#"{"k":"live","handle":"shop","room":"1","start":1000000,"at":1000000}"#,
            base,
            r#"{"k":"core","at":1000000,"gmv":100.0,"viewers":3}"#,
            r#"{"k":"sold","at":1060000,"id":"a","name":"iPad","n":1,"gmv":50.0,"total":2}"#,
            r#"{"k":"had","at":1070000,"id":"c","name":"Case","n":2,"gmv":20.0}"#,
            r#"{"k":"core","at":1070000,"gmv":170.0,"viewers":3}"#,
        ];
        lines.extend(more);
        fs::write(&p, lines.join("\n")).unwrap();
        let l = read(&p, &[]);
        let _ = fs::remove_dir_all(&dir);
        l
    }

    #[test]
    fn what_was_bought_after_the_live() {
        let base = r#"{"k":"base","at":1000000,"products":2,"sales":2,"gmv":100.0,"had":[["a","iPad",1,50.0],["b","POCO",1,50.0]]}"#;
        let end = r#"{"k":"end","at":1500000,"seen":1310000}"#;
        let again = r#"{"k":"later","at":5000000,"over":1300000,"gmv":279.8,"products":[["a","iPad",3,150.0],["b","POCO",1,50.0],["c","Case",2,20.0],["d","S26",1,60.0]]}"#;
        let l = later_file("all", base, &[end, again]).unwrap();
        // All of it is in the total; when the live was and how it sold stay as they were.
        assert_eq!((l.gmv_live, l.to, l.ended), (279.8, 1_070_000, true));
        assert_eq!(l.trend.iter().map(|t| t.1).sum::<f64>(), 70.0);
        let x = l.later.unwrap();
        assert_eq!((x.at, x.over, x.n), (5_000_000, 1_300_000, 2.0));
        assert!((x.gmv - 109.8).abs() < 0.01, "{}", x.gmv);
        let items: Vec<_> = x
            .items
            .iter()
            .map(|i| (i.id.as_str(), i.n, i.gmv))
            .collect();
        assert_eq!(items, [("a", 1.0, 50.0), ("d", 1.0, 60.0)]);
        assert_eq!(x.products.len(), 4);
        // Read once more: the last one counts.
        let more = r#"{"k":"later","at":9000000,"over":1300000,"gmv":170.0,"products":[]}"#;
        let l = later_file("last", base, &[end, again, more]).unwrap();
        let x = l.later.unwrap();
        assert_eq!((l.gmv_live, x.at, x.gmv, x.n), (170.0, 9_000_000, 0.0, 0.0));
        // On air again after all: its own numbers.
        let on = r#"{"k":"core","at":9100000,"gmv":300.0,"viewers":3}"#;
        let l = later_file("on", base, &[end, again, on]).unwrap();
        assert_eq!(
            (l.gmv_live, l.ended, l.later.is_none()),
            (300.0, false, true)
        );
    }

    #[test]
    fn what_is_not_known_of_what_was_bought_after() {
        let again = r#"{"k":"later","at":5000000,"over":1300000,"gmv":280.0,"products":[["a","iPad",3,150.0],["b","POCO",1,50.0],["c","Case",2,20.0],["d","S26",1,60.0]]}"#;
        // An older file, which does not say what each product had sold at first: how many, not
        // which.
        let old = r#"{"k":"base","at":1000000,"products":2,"sales":2,"gmv":100.0}"#;
        let end = r#"{"k":"end","at":1500000,"seen":1310000}"#;
        let x = later_file("old", old, &[end, again])
            .unwrap()
            .later
            .unwrap();
        assert_eq!((x.gmv, x.n, x.items.len()), (110.0, 2.0, 0));
        // The products seen do not add up to the live's GMV: only the baht.
        let short = r#"{"k":"base","at":1000000,"products":2,"sales":1,"gmv":50.0,"had":[["a","iPad",1,50.0]]}"#;
        let x = later_file("short", short, &[end, again])
            .unwrap()
            .later
            .unwrap();
        assert_eq!((x.gmv, x.n, x.items.len()), (110.0, 0.0, 0));
        // Nobody watched as it ended (the app was closed): not known when it sold.
        let l = later_file("away", old, &[again]).unwrap();
        assert_eq!(l.gmv_live, 280.0);
        assert_eq!(l.later.unwrap().gmv, 0.0);
    }

    #[test]
    fn moments_from_a_file() {
        let dir = std::env::temp_dir().join(format!("phang-moments-{}", std::process::id()));
        let _ = fs::create_dir_all(dir.join("sales"));
        let p = dir.join("sales/shop-1.jsonl");
        let lines = [
            r#"{"k":"live","handle":"shop","room":"1","start":1000000,"at":1000000}"#,
            r#"{"k":"base","at":1000000,"gmv":0}"#,
            r#"{"k":"pin","at":1000000,"end":null,"id":"a","name":"iPad Air 8"}"#,
            r#"{"k":"said","at":1060000,"to":1120000,"text":"ไอแพด แอร์ 8 กดเลย","w":[[1061000,"ไอแพด"],[1062000,"แอร์"],[1063000,"8"],[1064000,"กดเลย"]]}"#,
            r#"{"k":"sold","at":1130000,"id":"a","name":"iPad Air 8 M4","n":1,"gmv":28900}"#,
            r#"{"k":"sold","at":1140000,"id":"a","name":"iPad Air 8 M4","n":1,"gmv":28900}"#,
            r#"{"k":"sold","at":1150000,"id":"b","name":"POCO X8 PRO","n":1,"gmv":12973}"#,
            r#"{"k":"sold","at":1900000,"id":"b","name":"POCO X8 PRO","n":1,"gmv":12973}"#,
            r#"{"k":"end","at":2000000}"#,
        ];
        fs::write(&p, lines.join("\n")).unwrap();
        let l = read(&p, &[]).unwrap();
        assert_eq!(l.handle, "shop");
        assert!(l.ended);
        // Over when the last numbers came, not when that was noticed.
        assert_eq!(l.to, 1_900_000);
        // iPad Air 8 pinned from the start to the end (1000000..1900000), and it sold twice then.
        assert_eq!(l.pinned.len(), 1);
        assert_eq!(l.pinned[0].times, 1);
        assert!((l.pinned[0].minutes - 15.0).abs() < 1e-9);
        assert_eq!((l.pinned[0].sold_n, l.pinned[0].sold_gmv), (2.0, 57800.0));
        assert!(l.pinned[0].watched);
        // One line for a product, however often it sold; what sold in the same minute and was
        // not spoken of is on its own.
        let got: Vec<_> = l
            .moments
            .iter()
            .map(|m| (m.at, m.verdict, m.items.len(), m.items[0].n, m.gmv))
            .collect();
        assert_eq!(
            got,
            [
                (1_130_000, "said", 1, 2.0, 57800.0),
                (1_130_000, "unknown", 1, 1.0, 12973.0),
                (1_900_000, "unknown", 1, 1.0, 12973.0),
            ]
        );
        assert_eq!(l.moments[0].pinned.as_deref(), Some("iPad Air 8"));
        assert_eq!(l.moments[0].quote.as_ref().unwrap().of, "a");
        assert_eq!(l.moments[1].quote, None);
        assert!((l.gmv - 83746.0).abs() < 0.01);
        assert_eq!(of_channel(&dir, "@Shop", 30).0.len(), 1);
        assert!(of_channel(&dir, "other", 30).0.is_empty());
        // Taken for over, then numbers again: on again.
        let mut more = fs::read_to_string(&p).unwrap();
        more.push_str("\n{\"k\":\"core\",\"at\":2100000,\"gmv\":1,\"viewers\":3}");
        fs::write(&p, more).unwrap();
        assert!(!read(&p, &[]).unwrap().ended);
        assert_eq!(forget(&dir, "shop", Some("2")), 0);
        assert_eq!(forget(&dir, "shop", Some("1")), 1);
        assert!(of_channel(&dir, "@Shop", 30).0.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_became_text_late_is_read_in_the_order_it_was_said() {
        let dir = std::env::temp_dir().join(format!("phang-late-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("shop-1.jsonl");
        let t = 1_800_000_000_000i64;
        let said = |from: i64, text: &str| {
            format!(
                r#"{{"k":"said","at":{},"to":{},"text":"{text}"}}"#,
                t + from * 1000,
                t + (from + 15) * 1000
            )
        };
        fs::write(
            &p,
            [
                format!(r#"{{"k":"speech","at":{t},"ok":false,"why":"no Thai"}}"#),
                format!(r#"{{"k":"speech","at":{t},"ok":true}}"#),
                said(120, "สาม"),
                format!(
                    r#"{{"k":"sold","at":{},"id":"1","n":1,"gmv":5,"name":"iPad Air 8"}}"#,
                    t + 150_000
                ),
                // Kept during the live, text after it; the last one twice.
                said(60, "หนึ่ง"),
                said(75, "สอง"),
                said(75, "สอง"),
            ]
            .join("\n"),
        )
        .unwrap();
        let l = read(&p, &[]).unwrap();
        assert_eq!(l.moments[0].said, "หนึ่ง สอง สาม");
        assert!((l.heard_minutes - 0.75).abs() < 1e-9);
        assert_eq!(l.speech_off, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_quote_is_where_most_of_the_name_was_said() {
        let text = "ใครหาไอแพดอยู่ดูตัวนี้ก่อน ไอแพด แอร์ 8 เหลือสองหมื่นแปด ไอแพดกดเลยครับ";
        let (p, at) = plain_at(text);
        let hit = mention("iPad Air 8 M4 11 นิ้ว", &p).unwrap();
        assert_eq!(&p[hit.clone()], "ipadair8");
        let q = quote("a", text, &at, &hit).unwrap();
        assert_eq!(q.before, "ใครหาไอแพดอยู่ดูตัวนี้ก่อน ");
        assert_eq!(q.word, "ไอแพด แอร์ 8");
        assert_eq!(q.after, " เหลือสองหมื่นแปด ไอแพดกดเลยครับ");
        // As much of the name twice: the last time.
        let p = plain("ไอแพดมาแล้ว ไอแพดกดเลย");
        assert_eq!(mention("iPad Air 8", &p).map(|r| r.start), p.rfind("ipad"));
        // The model without the brand, said after the line alone.
        let text = "iPhone มีหลายรุ่น เอา 18 โปรแม็กซ์ ไหม";
        let (p, at) = plain_at(text);
        let hit = mention("iPhone 18 Promax (256GB)", &p).unwrap();
        assert_eq!(quote("a", text, &at, &hit).unwrap().word, "18 โปรแม็กซ์");
        // Another model of the line is not this product.
        assert_eq!(mention("iPhone 18 Promax", &plain("ไอโฟน 15 ธรรมดา")), None);
    }

    #[test]
    fn a_quote_is_not_cut_inside_a_thai_syllable() {
        let t = "กี่".repeat(40);
        for most in 10..20 {
            assert!(tail(&t, most).starts_with("…ก"));
            assert!(head(&t, most).ends_with("กี่…"));
        }
        let t = "เก".repeat(40);
        assert!((10..20).all(|most| head(&t, most).ends_with("ก…")));
        assert!((10..20).all(|most| tail(&t, most).starts_with("…เ")));
        let t = "แถมให้".repeat(20);
        for most in 10..20 {
            let first = tail(&t, most).chars().nth(1).unwrap();
            assert!(matches!(first, 'แ' | 'ม' | 'ใ'), "{first}");
        }
        // From and to a space, when one is near.
        assert_eq!(tail("หนึ่งสองสามสี่ ห้าหกเจ็ดแปด", 15), "…ห้าหกเจ็ดแปด");
        assert_eq!(head("ห้าหกเจ็ดแปด หนึ่งสองสามสี่", 15), "ห้าหกเจ็ดแปด…");
        assert_eq!(
            (tail(" สั้น", 15), head("สั้น ", 15)),
            ("สั้น".into(), "สั้น".into())
        );
    }

    #[test]
    fn the_running_total_becomes_a_rise_for_each_stretch() {
        let dir = std::env::temp_dir().join(format!("phang-trend-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("shop-1.jsonl");
        let core = |at: i64, gmv: f64| format!(r#"{{"k":"core","at":{at},"gmv":{gmv}}}"#);
        let pin = |id: &str, at: i64, end: i64| {
            format!(r#"{{"k":"pin","at":{at},"end":{end},"id":"{id}","name":"{id}"}}"#)
        };
        let lines = [
            // The products' own sum is not where the live's GMV started.
            r#"{"k":"base","at":990000,"gmv":40}"#.to_string(),
            pin("before", 500_000, 900_000),
            pin("seen", 500_000, 1_005_000),
            // Nothing sold yet: a start too, so the first sale is a rise.
            core(1_000_000, 0.0),
            core(1_010_000, 50.0),
            core(1_020_000, 50.0),
            // Closed for a few minutes: the rise counts where it was seen.
            core(1_500_000, 80.0),
            // An answer that came empty.
            core(1_510_000, 0.0),
            // Closed for longer: it sold at some time in between, and pins of that time are
            // known only from Partner Center's list.
            pin("missed", 1_600_000, 1_700_000),
            core(3_000_000, 400.0),
            core(3_010_000, 410.0),
        ];
        fs::write(&p, lines.join("\n")).unwrap();
        let l = read(&p, &[]).unwrap();
        assert_eq!(
            l.trend,
            [(900_000, 50.0), (1_500_000, 30.0), (3_000_000, 10.0)]
        );
        assert_eq!(l.away, [(1_510_000, 3_000_000)]);
        assert_eq!((l.gmv_at_start, l.gmv_live), (0.0, 410.0));
        let watched: Vec<&str> = l
            .pinned
            .iter()
            .filter(|p| p.watched)
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(watched, ["seen"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
