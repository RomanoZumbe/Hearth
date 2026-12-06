//! The room correction plugin's backend (room correction plan, part B).
//!
//! Routes (`/api/plugins/roomcorrection/r/…`, admins only):
//!
//! | route | does |
//! |---|---|
//! | `GET /info` | sweep settings, the limits, the targets |
//! | `GET /sweep` | the sweep as it is played (base64 16-bit mono 48 kHz) |
//! | `POST /measure` | `{output, channel, level_db, confirm, mic: "browser" or "input:<id>", position, label, extra_seconds}`: plays the sweep (and records the input; `extra_seconds`, up to 10, for a speaker that starts late) → `{id, sweep_seconds, record_seconds}` |
//! | `POST /measure/<id>/part` | `{part, samples}`: a piece of the browser's recording (base64 16-bit mono 48 kHz) |
//! | `POST /measure/<id>/analyse` | `{calibrated}` → the measurement (202 while an input still records) |
//! | `GET /measurements?output=` | the measurements of a speaker |
//! | `GET /measurements/<id>`, `DELETE /measurements/<id>` | one |
//! | `POST /fit` | `{ids, target, extras, options}` → measured (averaged), target, predicted, bands, errors |
//! | `POST /apply` | `{output, bands: [{…, channel}], target, measurement_id, replace}` → into the speaker's correction |
//! | `GET/PUT/DELETE /calibration` | the measurement mic's calibration file (`{text}`) |
//! | `POST /import/text` | `{text}` → the bands from REW / Equalizer APO / AutoEQ text, and their response |
//! | `POST /upload/<token>/part` | `{part, data}`: a piece of a file (base64) |
//! | `POST /import/fir` | `{token, name, output}` → the file (WAV, zip per rate, zip with .cfg) as the speaker's filter |
//! | `GET /pair?output=` | whether the speaker is a Sonos stereo pair (`pair` or null), its speaker levels |
//! | `PUT /pair/levels` | `{output, left, right}` (0–100): the pair's speaker levels |
//! | `POST /levels/compare` | `{left, right}` (measurement ids, the same speaker's left and right) → each side's perceived level and `diff_db` (left − right) |
//! | `POST /levels/next` | `{history: [{left, right, diff_db}]}` → `{action: "try"/"done"/"stuck", left, right, diff_db, why}` |

use hearth_plugin::serde_json::{json, Value};
use hearth_plugin::*;
use rc_dsp::fit::{self, Extras, Options, Target};
use rc_dsp::measure::{self, Calibration, Sweep};
use rc_dsp::{import, levels, peq};

const CAL_KEY: &str = "calibration";

fn bad(msg: &str) -> String {
    respond(400, &json!({ "error": msg }))
}

fn not_found() -> String {
    respond(404, &json!({ "error": "no such route" }))
}

fn num_setting(key: &str, default: f64) -> f64 {
    let v = &settings()[key];
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(default)
}

fn sweep() -> Sweep {
    Sweep { seconds: num_setting("sweep_seconds", 8.0).clamp(3.0, 9.0), ..Sweep::default() }
}

fn smoothing() -> f64 {
    num_setting("smoothing", 12.0).clamp(1.0, 48.0)
}

fn pcm16(samples: &[f32]) -> String {
    let mut b = Vec::with_capacity(samples.len() * 2);
    for v in samples {
        b.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b64::encode(&b)
}

fn targets() -> Value {
    json!([
        { "kind": "flat", "name": "Flat" },
        { "kind": "tilt", "name": "Room curve (a gentle fall)", "db_per_decade": -1.0 },
        { "kind": "harman", "name": "Harman-like in-room (approximate)", "bass_db": 5.0 },
        { "kind": "custom", "name": "Your own points", "points": [[20, 3], [200, 0], [20000, -3]] },
    ])
}

fn calibration() -> Option<Calibration> {
    let v = kv::get(Scope::Shared, CAL_KEY).ok()?;
    Calibration::parse(v["text"].as_str()?).ok()
}

fn id_from(path: &str, prefix: &str) -> Option<(i64, String)> {
    let rest = path.strip_prefix(prefix)?;
    let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
    Some((id.parse().ok()?, tail.to_string()))
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default()
}

fn clean(v: &[f64]) -> Vec<Value> {
    v.iter().map(|x| if x.is_finite() { json!((x * 100.0).round() / 100.0) } else { Value::Null }).collect()
}

// ---------- measuring ----------

fn measure(req: &Request) -> Result<String, Error> {
    let b = req.json();
    let output = b["output"].as_str().unwrap_or("").to_string();
    let channel = b["channel"].as_str().unwrap_or("both").to_string();
    if output.is_empty() {
        return Ok(bad("output: the speaker to measure"));
    }
    if !["left", "right", "both"].contains(&channel.as_str()) {
        return Ok(bad("channel: left, right or both"));
    }
    let level = b["level_db"].as_f64().unwrap_or(num_setting("level_db", -30.0));
    let confirm = b["confirm"].as_bool().unwrap_or(false);
    let mic = b["mic"].as_str().unwrap_or("browser").to_string();
    let position = b["position"].as_i64().unwrap_or(1).clamp(1, 99);
    let label = b["label"].as_str().unwrap_or("").chars().take(80).collect::<String>();
    let s = sweep();
    // a network speaker (Sonos, UPnP, Cast…) starts seconds after it's told to play: the page
    // asks for more recording then, so the end of the sweep isn't cut off
    let extra = b["extra_seconds"].as_f64().unwrap_or(0.0).clamp(0.0, 10.0);
    let record_seconds = s.seconds + 4.0 + extra;
    // Hearth's refusals (the level not confirmed, a grouped or busy speaker, an input that
    // can't be recorded) go back to the page as they are
    let capture = match mic.strip_prefix("input:") {
        Some(input) => match capture::start(input, record_seconds) {
            Ok(h) => Some(h),
            Err(e) => return Ok(bad(&e.to_string())),
        },
        None if mic == "browser" => None,
        None => return Ok(bad("mic: \"browser\" or \"input:<id>\"")),
    };
    let secs = match test_signal::play(&output, &channel, level, confirm, &s.signal()) {
        Ok(s) => s,
        Err(e) => return Ok(bad(&e.to_string())),
    };
    let (_, id) = db::exec(
        "INSERT INTO measurements (output, channel, position, label, mic, capture, level_db, sweep_seconds) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        &[json!(output), json!(channel), json!(position), json!(label), json!(mic), json!(capture), json!(level), json!(s.seconds)],
    )?;
    info(&format!("measuring {output} ({channel}, position {position}) with {mic}"));
    Ok(respond(200, &json!({ "id": id, "sweep_seconds": secs, "record_seconds": record_seconds, "rate": s.rate })))
}

fn add_part(id: i64, req: &Request) -> Result<String, Error> {
    let b = req.json();
    let part = b["part"].as_i64().unwrap_or(-1);
    let data = b["samples"].as_str().unwrap_or("");
    if !(0..400).contains(&part) || data.is_empty() {
        return Ok(bad("part (0…399) and samples (base64 16-bit) needed"));
    }
    let row = db::query("SELECT state, mic FROM measurements WHERE id = ?1", &[json!(id)])?;
    let Some(r) = row.rows.first() else { return Ok(respond(404, &json!({ "error": "no such measurement" }))) };
    if r[0] != "recording" || r[1] != "browser" {
        return Ok(bad("this measurement takes no more recording"));
    }
    db::exec("INSERT OR REPLACE INTO parts (measurement, part, data) VALUES (?1, ?2, ?3)", &[json!(id), json!(part), json!(data)])?;
    Ok(respond(200, &json!({ "ok": true })))
}

fn row_json(o: &serde_json::Map<String, Value>, full: bool) -> Value {
    let mut v = json!({
        "id": o["id"], "output": o["output"], "channel": o["channel"], "position": o["position"], "label": o["label"],
        "created": o["created"], "state": o["state"], "mic": o["mic"], "level_db": o["level_db"], "calibrated": o["calibrated"],
        "delay_ms": o["delay_ms"], "snr_db": o["snr_db"], "peak_db": o["peak_db"], "error": o["error"],
    });
    if full {
        let freqs: Value = o["freqs"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
        let raw: Value = o["db"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
        let (f, d) = (floats(&freqs), floats(&raw));
        if !f.is_empty() {
            v["freqs"] = json!(clean(&f));
            v["db"] = json!(clean(&measure::smooth(&f, &d, smoothing())));
        }
    }
    v
}

fn measurement(id: i64) -> Result<Option<serde_json::Map<String, Value>>, Error> {
    Ok(db::query("SELECT * FROM measurements WHERE id = ?1", &[json!(id)])?.objects().into_iter().next())
}

fn analyse(id: i64, req: &Request) -> Result<String, Error> {
    let Some(m) = measurement(id)? else { return Ok(respond(404, &json!({ "error": "no such measurement" }))) };
    if m["state"] == "done" {
        return Ok(respond(200, &row_json(&m, true)));
    }
    let use_cal = req.json()["calibrated"].as_bool().unwrap_or(true);
    let s = Sweep { seconds: m["sweep_seconds"].as_f64().unwrap_or(8.0), ..Sweep::default() };
    let recording: Vec<f32> = match m["capture"].as_i64() {
        Some(h) => match capture::take(h as u32) {
            Ok(None) => return Ok(respond(202, &json!({ "state": "recording" }))),
            Ok(Some((rate, samples))) => {
                if rate != s.rate {
                    return fail(id, &format!("the microphone input runs at {rate} Hz; measuring needs 48 kHz"));
                }
                samples
            }
            Err(e) => return fail(id, &e.to_string()),
        },
        None => {
            let parts = db::query("SELECT data FROM parts WHERE measurement = ?1 ORDER BY part", &[json!(id)])?;
            let mut all = Vec::new();
            for r in &parts.rows {
                match pcm16_decode(r[0].as_str().unwrap_or("")) {
                    Some(p) => all.extend(p),
                    None => return fail(id, "a part of the recording isn't base64 16-bit audio"),
                }
            }
            all
        }
    };
    let cal = if use_cal { calibration() } else { None };
    match measure::analyse(&recording, &s, 24.0, cal.as_ref()) {
        Ok(r) => {
            db::exec(
                "UPDATE measurements SET state = 'done', freqs = ?2, db = ?3, delay_ms = ?4, snr_db = ?5, peak_db = ?6, calibrated = ?7, error = NULL WHERE id = ?1",
                &[
                    json!(id),
                    json!(json!(clean(&r.freqs)).to_string()),
                    json!(json!(clean(&r.db)).to_string()),
                    json!(r.delay_ms),
                    json!(r.snr_db),
                    json!(r.recording_peak_db),
                    json!(cal.is_some() as i64),
                ],
            )?;
            db::exec("DELETE FROM parts WHERE measurement = ?1", &[json!(id)])?;
            let m = measurement(id)?.unwrap_or_default();
            let mut v = row_json(&m, true);
            let mut warn = Vec::new();
            if r.recording_peak_db > -1.0 {
                warn.push("the recording is clipping: lower the level or the mic gain");
            }
            if r.snr_db < 30.0 {
                warn.push("the recording is noisy: raise the level, or measure when it's quieter");
            }
            v["warnings"] = json!(warn);
            Ok(respond(200, &v))
        }
        Err(e) => fail(id, &e),
    }
}

fn fail(id: i64, why: &str) -> Result<String, Error> {
    db::exec("UPDATE measurements SET state = 'failed', error = ?2 WHERE id = ?1", &[json!(id), json!(why)])?;
    db::exec("DELETE FROM parts WHERE measurement = ?1", &[json!(id)])?;
    Ok(respond(422, &json!({ "error": why, "state": "failed" })))
}

/// A query value with %XX and + decoded.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                Ok(v) => {
                    out.push(v);
                    i += 3;
                    continue;
                }
                Err(_) => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn list(req: &Request) -> Result<String, Error> {
    let output = unescape(&req.param("output").unwrap_or_default());
    let rows = if output.is_empty() {
        db::query("SELECT * FROM measurements ORDER BY id DESC LIMIT 200", &[])?
    } else {
        db::query("SELECT * FROM measurements WHERE output = ?1 ORDER BY id DESC LIMIT 200", &[json!(output)])?
    };
    Ok(respond(200, &json!(rows.objects().iter().map(|o| row_json(o, false)).collect::<Vec<_>>())))
}

// ---------- targets and fitting ----------

fn averaged(ids: &[i64]) -> Result<(Vec<f64>, Vec<f64>, Vec<f64>), String> {
    let mut curves = Vec::new();
    let mut freqs = Vec::new();
    for id in ids {
        let m = measurement(*id).map_err(|e| e.to_string())?.ok_or(format!("no measurement {id}"))?;
        if m["state"] != "done" {
            return Err(format!("measurement {id} isn't finished"));
        }
        let f = floats(&m["freqs"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null));
        let d = floats(&m["db"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null));
        if !freqs.is_empty() && f.len() != freqs.len() {
            return Err("the measurements were made with different settings".into());
        }
        freqs = f;
        curves.push(measure::smooth(&freqs, &d, smoothing()));
    }
    if curves.is_empty() {
        return Err("choose at least one measurement".into());
    }
    let (mean, spread) = measure::average(&curves);
    Ok((freqs, mean, spread))
}

fn fit_route(req: &Request) -> Result<String, Error> {
    let b = req.json();
    let ids: Vec<i64> = b["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
    let (freqs, mean, spread) = match averaged(&ids) {
        Ok(x) => x,
        Err(e) => return Ok(bad(&e)),
    };
    let target: Target = serde_json::from_value(b["target"].clone()).unwrap_or(Target::Flat);
    let extras: Extras = serde_json::from_value(b["extras"].clone()).unwrap_or_default();
    let mut opts: Options = serde_json::from_value(b["options"].clone()).unwrap_or_default();
    opts.max_bands = opts.max_bands.clamp(1, 20);
    opts.max_boost_db = opts.max_boost_db.clamp(0.0, 6.0);
    opts.max_cut_db = opts.max_cut_db.clamp(0.0, 20.0);
    opts.f_lo = opts.f_lo.clamp(20.0, 20_000.0);
    opts.f_hi = opts.f_hi.clamp(opts.f_lo * 1.5, 20_000.0);
    let t = target.curve(&freqs, &extras);
    let f = fit::fit(&freqs, &mean, &t, &opts);
    let measured_shifted: Vec<f64> = mean.iter().map(|m| m + f.offset_db).collect();
    Ok(respond(
        200,
        &json!({
            "freqs": clean(&freqs), "measured": clean(&measured_shifted), "spread": clean(&spread), "target": clean(&t),
            "predicted": clean(&f.predicted), "bands": f.bands, "offset_db": f.offset_db,
            "error_before_db": f.error_before_db, "error_after_db": f.error_after_db, "options": opts,
        }),
    ))
}

fn apply(req: &Request) -> Result<String, Error> {
    let b = req.json();
    let output = b["output"].as_str().unwrap_or("").to_string();
    if output.is_empty() {
        return Ok(bad("output: the speaker"));
    }
    let bands: Vec<peq::Band> = match serde_json::from_value(b["bands"].clone()) {
        Ok(v) => v,
        Err(e) => return Ok(bad(&format!("bands: {e}"))),
    };
    let replace = b["replace"].as_bool().unwrap_or(true);
    let cur = correction::get(&output)?;
    let mut c = if cur["correction"].is_object() { cur["correction"].clone() } else { json!({}) };
    let channels: Vec<String> = bands.iter().map(|x| x.channel.clone()).collect();
    let mut peq_list: Vec<Value> = c["peq"].as_array().cloned().unwrap_or_default();
    if replace {
        // the channels these bands are for start over ("both" replaces everything)
        let all = channels.iter().any(|ch| ch == "both");
        peq_list.retain(|x| {
            let ch = x["channel"].as_str().unwrap_or("both");
            !all && !channels.iter().any(|c| c == ch)
        });
    }
    for band in &bands {
        let mut v = serde_json::to_value(band)?;
        v["enabled"] = json!(true);
        peq_list.push(v);
    }
    c["peq"] = json!(peq_list);
    c["enabled"] = json!(true);
    c["source"] = json!(if b["imported"].as_bool().unwrap_or(false) { "imported" } else { "measured" });
    if let Some(t) = b["target"].as_str() {
        c["target"] = json!(t);
    }
    if let Some(m) = b["measurement_id"].as_i64() {
        c["measurement_id"] = json!(m.to_string());
    }
    let out = correction::put(&output, &c)?;
    info(&format!("applied {} band(s) to {output}", bands.len()));
    Ok(respond(200, &out))
}

// ---------- importing ----------

fn import_text(req: &Request) -> Result<String, Error> {
    let text = req.json()["text"].as_str().unwrap_or("").to_string();
    match import::parse_eq_text(&text) {
        Ok(p) => {
            let freqs = measure::log_freqs(20.0, 20_000.0, 12);
            let mut response = json!({});
            for ch in ["both", "left", "right"] {
                let these: Vec<peq::Band> = p.bands.iter().filter(|b| b.channel == ch || b.channel == "both").cloned().collect();
                if ch == "both" || p.bands.iter().any(|b| b.channel == ch) {
                    response[ch] = json!(clean(&peq::response(&these, &freqs)));
                }
            }
            Ok(respond(200, &json!({ "preamp_db": p.preamp_db, "bands": p.bands, "skipped": p.skipped, "freqs": clean(&freqs), "response": response })))
        }
        Err(e) => Ok(bad(&e)),
    }
}

fn token_ok(t: &str) -> bool {
    !t.is_empty() && t.len() <= 40 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn upload_part(token: &str, req: &Request) -> Result<String, Error> {
    let b = req.json();
    let part = b["part"].as_i64().unwrap_or(-1);
    let data = b["data"].as_str().unwrap_or("");
    if !token_ok(token) || !(0..80).contains(&part) || data.is_empty() {
        return Ok(bad("a token, part (0…79) and data (base64) needed"));
    }
    // old unfinished uploads go
    db::exec("DELETE FROM uploads WHERE created < strftime('%s', 'now') - 3600", &[])?;
    db::exec("INSERT OR REPLACE INTO uploads (token, part, data) VALUES (?1, ?2, ?3)", &[json!(token), json!(part), json!(data)])?;
    Ok(respond(200, &json!({ "ok": true })))
}

fn import_fir(req: &Request) -> Result<String, Error> {
    let b = req.json();
    let token = b["token"].as_str().unwrap_or("");
    let name = b["name"].as_str().unwrap_or("filter.wav").to_string();
    let output = b["output"].as_str().unwrap_or("").to_string();
    if !token_ok(token) || output.is_empty() {
        return Ok(bad("token and output needed"));
    }
    let parts = db::query("SELECT data FROM uploads WHERE token = ?1 ORDER BY part", &[json!(token)])?;
    let mut bytes = Vec::new();
    for r in &parts.rows {
        bytes.extend(b64::decode(r[0].as_str().unwrap_or("")).ok_or_else(|| Error::msg("a part isn't base64"))?);
    }
    db::exec("DELETE FROM uploads WHERE token = ?1", &[json!(token)])?;
    if bytes.is_empty() {
        return Ok(bad("nothing was uploaded"));
    }
    let fir = match import::fir_from_upload(&name, &bytes) {
        Ok(f) => f,
        Err(e) => return Ok(bad(&e)),
    };
    let out = correction::fir(&output, &fir.name, &fir.wav)?;
    info(&format!("installed the filter {} on {output}", fir.name));
    Ok(respond(200, &json!({ "name": fir.name, "rate": fir.rate, "channels": fir.channels, "note": fir.note, "correction": out })))
}

// ---------- matching a stereo pair's sides (level match plan) ----------

fn pair_route(output: &str) -> Result<String, Error> {
    if output.is_empty() {
        return Ok(bad("output: the speaker"));
    }
    Ok(match pair_levels::get(output) {
        Ok(v) => respond(200, &v),
        Err(e) => bad(&e.to_string()),
    })
}

fn set_pair_levels(req: &Request) -> Result<String, Error> {
    let b = req.json();
    let output = b["output"].as_str().unwrap_or("");
    let (Some(l), Some(r)) = (b["left"].as_u64(), b["right"].as_u64()) else { return Ok(bad("left and right: 0 to 100")) };
    if output.is_empty() || l > 100 || r > 100 {
        return Ok(bad("output, left and right (0 to 100)"));
    }
    Ok(match pair_levels::set(output, l as u8, r as u8) {
        Ok(v) => {
            info(&format!("set the speaker levels of {output}: left {l}, right {r}"));
            respond(200, &v)
        }
        Err(e) => bad(&e.to_string()),
    })
}

/// A done measurement's own band level (from its unsmoothed response).
fn side_level(id: i64) -> Result<Result<(String, String, f64), String>, Error> {
    let Some(m) = measurement(id)? else { return Ok(Err(format!("no measurement {id}"))) };
    if m["state"] != "done" {
        return Ok(Err(format!("measurement {id} isn't finished")));
    }
    let freqs = floats(&m["freqs"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null));
    let db = floats(&m["db"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null));
    match levels::band_level(&freqs, &db) {
        Some(l) => Ok(Ok((m["output"].as_str().unwrap_or("").to_string(), m["channel"].as_str().unwrap_or("").to_string(), l))),
        None => Ok(Err(format!("measurement {id} has nothing between 200 Hz and 6 kHz"))),
    }
}

fn compare(req: &Request) -> Result<String, Error> {
    let b = req.json();
    let (Some(li), Some(ri)) = (b["left"].as_i64(), b["right"].as_i64()) else { return Ok(bad("left and right: measurement ids")) };
    let (l, r) = match (side_level(li)?, side_level(ri)?) {
        (Ok(l), Ok(r)) => (l, r),
        (Err(e), _) | (_, Err(e)) => return Ok(bad(&e)),
    };
    if l.0 != r.0 {
        return Ok(bad("both measurements must be of the same speaker"));
    }
    if l.1 != "left" || r.1 != "right" {
        return Ok(bad("the first must measure the left side, the second the right"));
    }
    Ok(respond(200, &json!({ "left_db": l.2, "right_db": r.2, "diff_db": l.2 - r.2 })))
}

fn next_route(req: &Request) -> Result<String, Error> {
    let b = req.json();
    let history: Vec<levels::Point> = b["history"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| Some(levels::Point { left: p["left"].as_u64()?.min(100) as u8, right: p["right"].as_u64()?.min(100) as u8, diff_db: p["diff_db"].as_f64().filter(|d| d.is_finite())? }))
                .collect()
        })
        .unwrap_or_default();
    Ok(match levels::next(&history) {
        None => bad("history: at least one measurement of both sides ({left, right, diff_db})"),
        Some(levels::Next::Try { left, right }) => respond(200, &json!({ "action": "try", "left": left, "right": right })),
        Some(levels::Next::Done { left, right, diff_db }) => respond(200, &json!({ "action": "done", "left": left, "right": right, "diff_db": diff_db })),
        Some(levels::Next::Stuck { left, right, diff_db, why }) => respond(200, &json!({ "action": "stuck", "left": left, "right": right, "diff_db": diff_db, "why": why })),
    })
}

// ---------- the routes ----------

#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;
    let (m, p) = (req.method.as_str(), req.path.as_str());
    let answer = match (m, p) {
        ("GET", "/info") => {
            let s = sweep();
            respond(
                200,
                &json!({
                    "sweep": { "seconds": s.seconds, "f1": s.f1, "f2": s.f2, "rate": s.rate },
                    "record_seconds": s.seconds + 4.0, "level_db": num_setting("level_db", -30.0), "max_level_db": -20.0,
                    "smoothing": smoothing(), "targets": targets(), "fit": Options::default(),
                    "calibration": calibration().map(|c| json!({ "points": c.points.len(), "sensitivity": c.sensitivity })),
                }),
            )
        }
        ("GET", "/sweep") => {
            let s = sweep();
            respond(200, &json!({ "rate": s.rate, "seconds": s.seconds, "samples": pcm16(&s.signal()) }))
        }
        ("POST", "/measure") => measure(&req)?,
        ("GET", "/measurements") => list(&req)?,
        ("POST", "/fit") => fit_route(&req)?,
        ("POST", "/apply") => apply(&req)?,
        ("GET", "/calibration") => {
            let v = kv::get(Scope::Shared, CAL_KEY).unwrap_or(Value::Null);
            respond(200, &json!({ "text": v["text"], "name": v["name"], "points": calibration().map(|c| c.points.len()) }))
        }
        ("PUT", "/calibration") => {
            let b = req.json();
            let text = b["text"].as_str().unwrap_or("").to_string();
            match Calibration::parse(&text) {
                Ok(c) if text.len() < 60_000 => {
                    kv::set(Scope::Shared, CAL_KEY, &json!({ "text": text, "name": b["name"] }))?;
                    respond(200, &json!({ "points": c.points.len(), "sensitivity": c.sensitivity }))
                }
                Ok(_) => bad("the calibration file is too big"),
                Err(e) => bad(&e),
            }
        }
        ("DELETE", "/calibration") => {
            kv::remove(Scope::Shared, CAL_KEY)?;
            respond(200, &json!({ "ok": true }))
        }
        ("POST", "/import/text") => import_text(&req)?,
        ("POST", "/import/fir") => import_fir(&req)?,
        ("GET", "/pair") => pair_route(&unescape(&req.param("output").unwrap_or_default()))?,
        ("PUT", "/pair/levels") => set_pair_levels(&req)?,
        ("POST", "/levels/compare") => compare(&req)?,
        ("POST", "/levels/next") => next_route(&req)?,
        _ => {
            if let Some((id, tail)) = id_from(p, "/measure/") {
                match (m, tail.as_str()) {
                    ("POST", "part") => add_part(id, &req)?,
                    ("POST", "analyse") => analyse(id, &req)?,
                    _ => not_found(),
                }
            } else if let Some((id, _)) = id_from(p, "/measurements/") {
                match m {
                    "GET" => match measurement(id)? {
                        Some(o) => respond(200, &row_json(&o, true)),
                        None => respond(404, &json!({ "error": "no such measurement" })),
                    },
                    "DELETE" => {
                        db::exec("DELETE FROM parts WHERE measurement = ?1", &[json!(id)])?;
                        db::exec("DELETE FROM measurements WHERE id = ?1", &[json!(id)])?;
                        respond(200, &json!({ "ok": true }))
                    }
                    _ => not_found(),
                }
            } else if let Some(token) = p.strip_prefix("/upload/").and_then(|r| r.strip_suffix("/part")) {
                if m == "POST" {
                    upload_part(token, &req)?
                } else {
                    not_found()
                }
            } else {
                not_found()
            }
        }
    };
    Ok(answer)
}
