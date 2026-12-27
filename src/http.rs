//! Web requests through WinHTTP, which is part of Windows: nothing to carry along, and it picks up
//! an encrypted session where it left it, so that a new connection costs a fraction of the first one.
use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::*;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Networking::WinHttp::*;

type Res<T> = std::result::Result<T, String>;
/// More than any answer we ask for.
const MOST: usize = 8 << 20;

struct Handle(*mut c_void);
// WinHTTP handles may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Handle {
    fn new(p: *mut c_void) -> Res<Handle> {
        if p.is_null() { Err(last()) } else { Ok(Handle(p)) }
    }
    fn set(&self, option: u32, v: u32) {
        // All of them are improvements that an older Windows may do without.
        let _ = unsafe { WinHttpSetOption(Some(self.0), option, Some(&v.to_ne_bytes())) };
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}
fn last() -> String {
    said(Error::from_thread())
}
fn said(e: Error) -> String {
    // The number of WinHTTP, out of the wider one of Windows.
    match e.code().0 as u32 & 0xffff {
        12002 => "timeout".into(),
        12007 => "host not found".into(),
        12029 | 12030 => "no connection".into(),
        12175 => "not secure".into(),
        _ => format!("network error {:08x}", e.code().0),
    }
}

/// One for the whole program: connections are shared, and closed by Windows when idle.
fn session() -> Res<&'static Handle> {
    static S: OnceLock<Res<Handle>> = OnceLock::new();
    S.get_or_init(|| {
        let agent = w!("rain-widget/0.1");
        let named = std::env::var("HTTPS_PROXY").ok().and_then(|p| proxy(&p).map(HSTRING::from));
        let named = named.and_then(|p| Handle::new(unsafe { WinHttpOpen(agent, WINHTTP_ACCESS_TYPE_NAMED_PROXY, &p, PCWSTR::null(), 0) }).ok());
        let s = match named {
            Some(s) => s,
            None => Handle::new(unsafe { WinHttpOpen(agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0) })?,
        };
        unsafe { WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 20_000).map_err(|e| e.to_string())? };
        // Not "deflate": Windows and some servers do not mean the same thing by it.
        s.set(WINHTTP_OPTION_DECOMPRESSION, WINHTTP_DECOMPRESSION_FLAG_GZIP);
        s.set(WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, WINHTTP_PROTOCOL_FLAG_HTTP2);
        s.set(WINHTTP_OPTION_MAX_CONNS_PER_SERVER, 6);
        // Some servers lose every third connection over IPv6: do not wait ten seconds before the other way.
        s.set(WINHTTP_OPTION_IPV6_FAST_FALLBACK, 1);
        Ok(s)
    }).as_ref().map_err(Clone::clone)
}

/// Host and port of a proxy as people write it. A name and password in it are left out.
fn proxy(p: &str) -> Option<&str> {
    let p = p.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    let p = p.rsplit('@').next()?;
    (!p.is_empty()).then_some(p)
}

/// As it has to look in a link.
fn quoted(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~,".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The status and the body behind an https link. Errors never contain the link, which may hold a token.
pub fn get(url: &str, q: &[(&str, &str)]) -> Res<(u16, Vec<u8>)> {
    ask(url, q, None, None)
}
/// Bytes `from..to` only. The status is 206, or 200 with everything from a server that does not know how.
pub fn part(url: &str, from: u64, to: u64) -> Res<(u16, Vec<u8>)> {
    ask(url, &[], Some((from, to)), None)
}
/// The same as `get` for an address that wants a JSON text sent to it.
pub fn post(url: &str, json: &str) -> Res<(u16, Vec<u8>)> {
    ask(url, &[], None, Some(json))
}
fn ask(url: &str, q: &[(&str, &str)], part: Option<(u64, u64)>, json: Option<&str>) -> Res<(u16, Vec<u8>)> {
    let (host, path) = split(url).ok_or("not an https link")?;
    let mut path = path.to_string();
    for (i, (k, v)) in q.iter().enumerate() {
        path += &format!("{}{k}={}", if i == 0 { '?' } else { '&' }, quoted(v));
    }
    unsafe {
        let to = Handle::new(WinHttpConnect(session()?.0, &HSTRING::from(host), 443, 0))?;
        let r = Handle::new(WinHttpOpenRequest(to.0, if json.is_some() { w!("POST") } else { w!("GET") }, &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        r.set(WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES);
        if part.is_some() {
            // A piece of a packed answer could not be unpacked.
            r.set(WINHTTP_OPTION_DECOMPRESSION, 0);
        }
        let head = match part {
            Some((a, b)) => Some(format!("Range: bytes={a}-{}", b.saturating_sub(1))),
            None => json.map(|_| "Content-Type: application/json".into()),
        };
        let head: Option<Vec<u16>> = head.map(|h: String| h.encode_utf16().collect());
        let (body, n) = json.map_or((None, 0), |j| (Some(j.as_ptr() as *const c_void), j.len() as u32));
        WinHttpSendRequest(r.0, head.as_deref(), body, n, n, 0).map_err(|e| format!("SendRequest: {}", said(e)))?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| format!("ReceiveResponse: {}", said(e)))?;
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as _), &mut n, std::ptr::null_mut()).map_err(|e| format!("QueryHeaders: {}", said(e)))?;
        // This one answers afresh each time; others hand out the date of a kept copy.
        if host == "api.open-meteo.com" {
            let (mut d, mut n) = (SYSTEMTIME::default(), size_of::<SYSTEMTIME>() as u32);
            if WinHttpQueryHeaders(r.0, WINHTTP_QUERY_DATE | WINHTTP_QUERY_FLAG_SYSTEMTIME, PCWSTR::null(), Some(&mut d as *mut _ as _), &mut n, std::ptr::null_mut()).is_ok() {
                crate::sys::told_time(crate::sys::from_utc(&d));
            }
        }
        let start = std::time::Instant::now();
        let mut out = vec![];
        loop {
            // Each piece has its time limit, but a trickle would go on for ever.
            let s = start.elapsed().as_secs();
            if s > 300 || (s > 40 && (out.len() as u64) < s * 2048) {
                return Err("too slow".into());
            }
            let had = out.len();
            out.resize(had + 16_384, 0);
            let mut n = 0;
            WinHttpReadData(r.0, out[had..].as_mut_ptr() as _, 16_384, &mut n).map_err(|e| format!("ReadData: {}", said(e)))?;
            out.truncate(had + n as usize);
            if n == 0 {
                return Ok((status as u16, out));
            }
            // Someone on the way does not know about ranges: the rest is of no use.
            if part.is_some_and(|p| status == 200 && out.len() as u64 >= p.1) {
                return Ok((200, out));
            }
            if out.len() > MOST {
                return Err("answer too long".into());
            }
        }
    }
}

fn split(url: &str) -> Option<(&str, &str)> {
    let u = url.strip_prefix("https://")?;
    let i = u.find('/').unwrap_or(u.len());
    (i > 0).then(|| (&u[..i], if i == u.len() { "/" } else { &u[i..] }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links() {
        assert_eq!(split("https://a.fr/b/c?d=1"), Some(("a.fr", "/b/c?d=1")));
        assert_eq!(split("https://a.fr"), Some(("a.fr", "/")));
        assert_eq!(["", " ", "http://p:80/", "https://user:p@w@host:3128", "host:1"].map(proxy), [None, None, Some("p:80"), Some("host:3128"), Some("host:1")]);
        assert_eq!((split("http://a.fr/"), split("https:///x")), (None, None));
        assert_eq!(quoted("12 rue de l'Église & co"), "12%20rue%20de%20l%27%C3%89glise%20%26%20co");
    }
}
