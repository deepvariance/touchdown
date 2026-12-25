//! Images, video, speech and music. Every call returns the finished file's bytes.

use crate::http::Body;
use crate::{Cancel, Error, ErrorKind, Kind, ModelInfo, Provider};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct MediaRequest {
    pub prompt: String,
    /// `16:9` or `1024x1024`; the model's nearest size is used.
    pub size: Option<String>,
    pub seconds: Option<u64>,
    pub lyrics: Option<String>,
    pub voice: Option<String>,
    /// Bytes of an image to edit or animate, or a video to upscale.
    pub input: Option<Vec<u8>>,
}

pub struct Media {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
    /// The price the server reported, or our estimate.
    pub cost: f64,
}

fn invalid(m: impl Into<String>) -> Error {
    Error::new(ErrorKind::Invalid, m)
}

/// The file type, read from the first bytes rather than trusted from a header.
pub fn sniff(b: &[u8]) -> Option<(&'static str, &'static str)> {
    Some(match b {
        [0x89, b'P', b'N', b'G', ..] => ("png", "image/png"),
        [0xff, 0xd8, 0xff, ..] => ("jpg", "image/jpeg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ("webp", "image/webp"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', b'E', ..] => ("wav", "audio/wav"),
        [b'G', b'I', b'F', b'8', ..] => ("gif", "image/gif"),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => ("mp4", "video/mp4"),
        [b'I', b'D', b'3', ..] | [0xff, 0xe0..=0xff, ..] => ("mp3", "audio/mpeg"),
        [b'f', b'L', b'a', b'C', ..] => ("flac", "audio/flac"),
        [b'O', b'g', b'g', b'S', ..] => ("ogg", "audio/ogg"),
        _ => return None,
    })
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn data_url(bytes: &[u8]) -> Result<String, Error> {
    let (_, mime) =
        sniff(bytes).ok_or_else(|| invalid("the input file is not a supported image or video"))?;
    Ok(format!("data:{mime};base64,{}", base64(bytes)))
}

fn shape(s: &str) -> Option<f64> {
    let (w, h) = s.split_once([':', 'x'])?;
    let (w, h): (f64, f64) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w > 0.0 && h > 0.0).then_some(w / h)
}

/// Picks the exact size if the model has it, otherwise the closest shape (largest first).
pub fn pick_size(options: &Value, wanted: &str) -> Option<String> {
    let list: Vec<&str> = options.as_array()?.iter().filter_map(Value::as_str).collect();
    if let Some(hit) = list.iter().find(|s| s.eq_ignore_ascii_case(wanted)) {
        return Some(hit.to_string());
    }
    let want = shape(wanted)?;
    let area = |s: &str| {
        s.split_once('x')
            .and_then(|(w, h)| Some(w.parse::<f64>().ok()? * h.parse::<f64>().ok()?))
            .unwrap_or(0.0)
    };
    list.iter()
        .filter_map(|s| Some((s, (shape(s)?.ln() - want.ln()).abs())))
        .min_by(|a, b| a.1.total_cmp(&b.1).then(area(b.0).total_cmp(&area(a.0))))
        .map(|(s, _)| s.to_string())
}

/// Shape (width / height) and size of what a request will make, to show while it is being made.
pub fn frame(m: &ModelInfo, r: &MediaRequest) -> (f64, String) {
    let (sizes, shapes) = (&m.raw["sizes"], &m.raw["aspect_ratios"]);
    let list = if sizes.is_array() { sizes } else { shapes };
    let usual = || m.raw["size_default"].as_str().or(m.raw["aspect_default"].as_str()).map(String::from);
    let name = r.size.as_deref().and_then(|w| pick_size(list, w)).or_else(usual).unwrap_or_default();
    if let (Some(w), Some(h)) = (sizes[&name][0].as_f64(), sizes[&name][1].as_f64())
        && w > 0.0
        && h > 0.0
    {
        return (w / h, format!("{w} × {h}"));
    }
    match shape(&name) {
        Some(s) => (s, name.replace('x', " × ")),
        None => (if m.kind == Kind::Video { 16.0 / 9.0 } else { 1.0 }, String::new()),
    }
}

/// What a request should cost, shown before it runs.
pub fn estimate(m: &ModelInfo, r: &MediaRequest) -> f64 {
    let n = |k: &str| m.raw[k].as_f64();
    match m.kind {
        Kind::Image => n("price_per_image_usd").unwrap_or(0.0),
        Kind::Video => n("price_per_clip_usd").unwrap_or_else(|| {
            let size = r.size.as_deref().or(m.raw["size_default"].as_str()).unwrap_or("720p");
            // The length is only known to the server, so assume the longest clip allowed.
            m.raw["price_per_second_by_size_usd"][size].as_f64().unwrap_or(0.0)
                * n("max_seconds").unwrap_or(60.0)
        }),
        Kind::Music => {
            let secs = r.seconds.unwrap_or(m.raw["duration_s"]["default"].as_u64().unwrap_or(30)) as f64;
            (n("price_per_second_usd").unwrap_or(0.0) * secs).max(n("minimum_price_usd").unwrap_or(0.0))
        }
        Kind::Tts => {
            n("price_per_thousand_characters_usd").unwrap_or(0.0) * r.prompt.chars().count() as f64 / 1000.0
        }
        _ => 0.0,
    }
}

fn unique() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let part = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

fn finish(bytes: Vec<u8>, cost: f64) -> Result<Media, Error> {
    let (extension, _) = sniff(&bytes).ok_or_else(|| invalid("the server sent an unknown file type"))?;
    Ok(Media { bytes, extension, cost })
}

impl Provider {
    pub fn make(
        &self,
        m: &ModelInfo,
        r: &MediaRequest,
        cancel: &Cancel,
        on: &mut dyn FnMut(&str),
    ) -> Result<Media, Error> {
        if !m.available {
            return Err(invalid(format!("{} is not available yet", m.id)));
        }
        match m.kind {
            Kind::Image | Kind::Music => self.generation(m, r, cancel, on),
            Kind::Video => self.video(m, r, cancel, on),
            Kind::Tts => self.speak(m, r),
            _ => Err(invalid(format!("{} does not make media files", m.id))),
        }
    }

    fn generation(
        &self,
        m: &ModelInfo,
        r: &MediaRequest,
        cancel: &Cancel,
        on: &mut dyn FnMut(&str),
    ) -> Result<Media, Error> {
        let mut body = json!({"model": m.id, "prompt": r.prompt});
        if m.kind == Kind::Music {
            body["lyrics"] = json!(r.lyrics.as_deref().unwrap_or("[inst]"));
            if let Some(s) = r.seconds {
                body["duration"] = json!(s);
            }
        } else {
            if let Some(want) = &r.size {
                // Some models take a pixel size, others a shape.
                let field = if m.raw["sizes"].is_array() {
                    ("sizes", "size")
                } else {
                    ("aspect_ratios", "aspect_ratio")
                };
                let size = pick_size(&m.raw[field.0], want)
                    .ok_or_else(|| invalid(format!("size `{want}` should look like 16:9 or 1024x1024")))?;
                body[field.1] = json!(size);
            }
            if let Some(b) = &r.input {
                body["image"] = json!(data_url(b)?);
            }
        }
        // The same id on a retry returns the first run instead of charging twice.
        let id = unique();
        let mut tries = 0;
        let mut run = loop {
            match self.call("POST", "generations", &[("idempotency-key", &id)], Body::Json(body.clone())) {
                Ok((_, b)) => {
                    break serde_json::from_slice::<Value>(&b).map_err(|_| invalid("unreadable answer"))?;
                }
                Err(e) if e.can_retry() && tries < 4 => {
                    tries += 1;
                    cancel.sleep(Duration::from_secs(e.retry_after.unwrap_or(2 << tries).min(30)))?;
                }
                Err(e) => return Err(e),
            }
        };
        let id = run["id"].as_str().ok_or_else(|| invalid("the server sent no run id"))?.to_string();
        let started = Instant::now();
        let mut errors = 0;
        while matches!(run["status"].as_str(), Some("queued" | "running")) {
            if let Err(e) = cancel.check() {
                let _ = self.call("POST", &format!("generations/{id}/cancel"), &[], Body::None);
                return Err(e);
            }
            on(&format!("{} {}s", run["status"].as_str().unwrap_or(""), started.elapsed().as_secs()));
            match self.json("GET", &format!("generations/{id}?wait=5"), Body::None) {
                Ok(v) => (run, errors) = (v, 0),
                Err(e) if e.can_retry() && errors < 5 => {
                    errors += 1;
                    cancel.sleep(Duration::from_secs(2))?;
                }
                Err(e) => return Err(e),
            }
        }
        if run["status"] != "done" {
            return Err(job_error(&run));
        }
        let url = run["result"]["outputs"][0]["url"]
            .as_str()
            .or(run["result"]["image_url"].as_str())
            .ok_or_else(|| invalid("the finished run has no file"))?;
        let bytes = self.fetch(url, cancel)?;
        finish(bytes, run["price_usd"].as_f64().unwrap_or_else(|| estimate(m, r)))
    }

    fn video(
        &self,
        m: &ModelInfo,
        r: &MediaRequest,
        cancel: &Cancel,
        on: &mut dyn FnMut(&str),
    ) -> Result<Media, Error> {
        let mut body = json!({"model": m.id});
        if let Some(want) = &r.size {
            let size = pick_size(&m.raw["sizes"], want)
                .ok_or_else(|| invalid(format!("{} does not offer size `{want}`", m.id)))?;
            body["size"] = json!(size);
        }
        if m.raw["billed_by"] == "input_video" {
            let b = r.input.as_ref().ok_or_else(|| invalid("this model needs an input video"))?;
            body["input_video"] = json!(data_url(b)?);
        } else {
            body["prompt"] = json!(r.prompt);
            if let Some(s) = r.seconds {
                let allowed: Vec<u64> =
                    m.raw["seconds"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
                body["seconds"] = json!(allowed.iter().min_by_key(|a| a.abs_diff(s)).copied().unwrap_or(s));
            }
            if let Some(b) = &r.input {
                body["input_reference"] = json!(data_url(b)?);
            }
        }
        // Not retried: a second start could make, and charge for, a second clip.
        let mut job = self.json("POST", "videos", Body::Json(body))?;
        let id = job["id"].as_str().ok_or_else(|| invalid("the server sent no video id"))?.to_string();
        let started = Instant::now();
        let mut errors = 0;
        while matches!(job["status"].as_str(), Some("queued" | "in_progress")) {
            cancel.check()?;
            on(&format!(
                "{} {}s",
                job["status"].as_str().unwrap_or("").replace('_', " "),
                started.elapsed().as_secs()
            ));
            match self.json("GET", &format!("videos/{id}?wait=5"), Body::None) {
                Ok(v) => (job, errors) = (v, 0),
                Err(e) if e.can_retry() && errors < 5 => {
                    errors += 1;
                    cancel.sleep(Duration::from_secs(2))?;
                }
                Err(e) => return Err(e),
            }
        }
        if job["status"] != "completed" {
            return Err(job_error(&job));
        }
        let bytes = self.fetch(&format!("videos/{id}/content"), cancel)?;
        finish(bytes, job["price_usd"].as_f64().unwrap_or_else(|| estimate(m, r)))
    }

    fn speak(&self, m: &ModelInfo, r: &MediaRequest) -> Result<Media, Error> {
        let mut body = json!({"model": m.id, "input": r.prompt});
        if let Some(v) = r.voice.as_deref().or(m.raw["voice_default"].as_str()) {
            body["voice"] = json!(v);
        }
        let (_, bytes) = self.call("POST", "audio/speech", &[], Body::Json(body))?;
        finish(bytes, estimate(m, r))
    }

    /// Finished files can be fetched once, so a dropped download is tried again.
    fn fetch(&self, path: &str, cancel: &Cancel) -> Result<Vec<u8>, Error> {
        let mut tries = 0;
        loop {
            match self.call("GET", path, &[], Body::None) {
                Ok((_, b)) => return Ok(b),
                Err(e) if e.can_retry() && tries < 3 => {
                    tries += 1;
                    cancel.sleep(Duration::from_secs(2))?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Returns the transcript and the cost.
    pub fn transcribe(&self, m: &ModelInfo, audio: &[u8]) -> Result<(String, f64), Error> {
        let max = m.raw["max_file_bytes"].as_u64().unwrap_or(25 << 20);
        if audio.len() as u64 > max {
            return Err(invalid(format!("the audio is larger than {} MB", max >> 20)));
        }
        let (ext, mime) = sniff(audio).ok_or_else(|| invalid("not a supported audio file"))?;
        let mark = format!("----touchdown{}", unique());
        let mut body = format!(
            "--{mark}\r\ncontent-disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{mark}\r\n\
             content-disposition: form-data; name=\"file\"; filename=\"audio.{ext}\"\r\ncontent-type: {mime}\r\n\r\n",
            m.id
        )
        .into_bytes();
        body.extend_from_slice(audio);
        body.extend_from_slice(format!("\r\n--{mark}--\r\n").as_bytes());
        let v = self.json(
            "POST",
            "audio/transcriptions",
            Body::Raw(format!("multipart/form-data; boundary={mark}"), body),
        )?;
        let secs = v["usage"]["seconds"].as_f64().unwrap_or(0.0);
        let cost = m.raw["price_per_minute_usd"].as_f64().unwrap_or(0.0) * secs / 60.0;
        Ok((v["text"].as_str().unwrap_or("").trim().to_string(), cost))
    }
}

fn job_error(job: &Value) -> Error {
    let e = &job["error"];
    let code = e["code"].as_str().or(e["type"].as_str()).unwrap_or("");
    invalid(match code {
        "model_starting" | "timed_out" => {
            "the model did not start in time; nothing was charged, try again".into()
        }
        "model_busy" => "the model is busy; nothing was charged, try again".into(),
        "" => format!("the run ended as {}", job["status"].as_str().unwrap_or("failed")),
        code => format!("the run failed ({code}); nothing was charged"),
    })
}
