//! Reading a connection URL on the host, so that its password never makes a round trip through a
//! client. No error here holds any part of the URL.

use fugue_platform::errcode::{Code, Error};
use zeroize::Zeroizing;

use crate::model::{Engine, SslMode, MAX_URL_BYTES};
use crate::validate::{lower, validate_host};

/// What a URL says. The password is apart and wiped on drop.
pub(crate) struct Url {
    pub(crate) engine: Engine,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) database: String,
    pub(crate) user: String,
    pub(crate) ssl_mode: Option<SslMode>,
    pub(crate) ssl_ca_path: String,
    pub(crate) ssl_cert_path: String,
    pub(crate) ssl_key_path: String,
    pub(crate) password: Zeroizing<Vec<u8>>,
}

fn bad() -> Error {
    Error::new(Code::DatabaseInvalidURL, "the connection URL is not valid")
}

fn text(bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes).map_err(|_| bad())
}

/// The decoded parameters of a query, as Go's `url.Values`: a pair with `;` or a bad escape is
/// left out, and the first value of a name counts.
struct Query(Vec<(Vec<u8>, Zeroizing<Vec<u8>>)>);

impl Query {
    fn read(query: &str) -> Self {
        let decode = |word: &str| {
            // `+` is a space. The copy may hold the password.
            let spaced = Zeroizing::new(word.replace('+', " "));
            fugue_urlpolicy::path_unescape(&spaced).map(Zeroizing::new)
        };
        let pairs = query.split('&').filter(|pair| !pair.is_empty() && !pair.contains(';')).filter_map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            Some((decode(name)?.to_vec(), decode(value)?))
        });
        Self(pairs.collect())
    }

    fn get(&self, name: &str) -> &[u8] {
        self.0.iter().find(|(found, _)| found == name.as_bytes()).map_or(&[], |(_, value)| value)
    }

    fn first(&self, names: &[&str]) -> &[u8] {
        names.iter().map(|name| self.get(name)).find(|value| !value.is_empty()).unwrap_or(&[])
    }

    /// Every value said under one of `names`, in any ASCII case of them.
    fn all<'a>(&'a self, names: &'a [&str]) -> impl Iterator<Item = &'a [u8]> {
        let named = |found: &[u8]| names.iter().any(|name| found.eq_ignore_ascii_case(name.as_bytes()));
        self.0.iter().filter(move |(found, value)| named(found) && !value.is_empty()).map(|(_, value)| value.as_slice())
    }

    /// Whether some value of `names` is `true` and whether some is `false`; no other is known.
    fn said(&self, names: &[&str]) -> Result<[bool; 2], Error> {
        let mut said = [false, false];
        for value in self.all(names) {
            let off = value.eq_ignore_ascii_case(b"false");
            if !off && !value.eq_ignore_ascii_case(b"true") {
                return Err(bad());
            }
            said = [said[0] || !off, said[1] || off];
        }
        Ok(said)
    }
}

/// The spellings of libpq and of MySQL. The "try, then fall back" modes mean `require`: never a
/// silent fall back to plaintext. Any other value is refused rather than read as a weaker one.
fn ssl_mode_of(value: &str) -> Result<SslMode, Error> {
    match lower(value).as_str() {
        "disable" | "disabled" => Ok(SslMode::Disable),
        "require" | "required" | "prefer" | "preferred" | "allow" => Ok(SslMode::Require),
        "verify-ca" | "verify_ca" => Ok(SslMode::VerifyCa),
        "verify-full" | "verify_identity" | "verify-identity" => Ok(SslMode::VerifyFull),
        _ => Err(bad()),
    }
}

/// The mode the TLS parameters ask for together. Where they disagree the URL is refused, so that
/// nothing is read as weaker than it says.
fn tls_mode(query: &Query) -> Result<Option<SslMode>, Error> {
    let mut mode = None;
    for value in query.all(&["sslmode", "ssl-mode"]) {
        let one = ssl_mode_of(&String::from_utf8_lossy(value))?;
        if mode.replace(one).is_some_and(|other| other != one) {
            return Err(bad());
        }
    }
    let [on, off] = query.said(&["useSSL", "ssl", "tls", "requireSSL"])?;
    let [verify, _] = query.said(&["verifyServerCertificate"])?;
    // Two answers, whatever a mode beside them says.
    if off && (on || verify) {
        return Err(bad());
    }
    match mode {
        Some(SslMode::Disable) if on || verify => Err(bad()),
        Some(mode) if verify => Ok(Some(mode.max(SslMode::VerifyCa))),
        Some(mode) => Ok(Some(mode)),
        None if verify => Ok(Some(SslMode::VerifyCa)),
        None if on => Ok(Some(SslMode::Require)),
        None => Ok(off.then_some(SslMode::Disable)),
    }
}

/// `pair` in lower case, with every escape that can be read decoded, so that none hides a name. It
/// may hold the password.
fn readable(pair: &str) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(pair.len()));
    let mut rest = pair.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let digits = tail.get(..2).filter(|_| byte == b'%').filter(|two| two.iter().all(u8::is_ascii_hexdigit));
        let escaped = digits.and_then(|two| std::str::from_utf8(two).ok()).and_then(|two| u8::from_str_radix(two, 16).ok());
        out.push(escaped.unwrap_or(byte).to_ascii_lowercase());
        rest = if escaped.is_some() { tail.get(2..).unwrap_or_default() } else { tail };
    }
    out
}

/// Refuses what would be read as less than it says: an `@` behind the authority, which an
/// unencoded password leaves there, and a TLS parameter that does not decode. The `user` and
/// `password` parameters may hold an `@`.
fn check_reading(rest: &str, query: &str) -> Result<(), Error> {
    let after = rest.split_once("://").and_then(|(_, tail)| tail.find(['/', '?', '#']).and_then(|at| tail.get(at..))).unwrap_or("");
    let (path, params) = after.split_once('?').unwrap_or((after, ""));
    let (params, fragment) = params.split_once('#').unwrap_or((params, ""));
    let named = |pair: &str| matches!(pair.split_once('='), Some(("user" | "password", _)));
    if path.contains('@') || fragment.contains('@') || params.split('&').any(|pair| pair.contains('@') && !named(pair)) {
        return Err(bad());
    }
    let decodes = |word: &str| fugue_urlpolicy::path_unescape(&Zeroizing::new(word.replace('+', " "))).map(Zeroizing::new).is_some();
    let dropped = |pair: &str| pair.contains(';') || pair.split('=').any(|word| !decodes(word));
    let about_tls = |pair: &str| {
        let read = readable(pair);
        ["ssl", "tls", "verifyserver"].iter().any(|word| read.windows(word.len()).any(|found| found == word.as_bytes()))
    };
    if query.split('&').any(|pair| dropped(pair) && about_tls(pair)) {
        return Err(bad());
    }
    Ok(())
}

fn port_of(digits: &[u8], engine: Engine) -> Result<u16, Error> {
    if digits.is_empty() {
        return Ok(engine.default_port());
    }
    let number = std::str::from_utf8(digits).ok().and_then(|d| d.parse::<u16>().ok());
    number.filter(|port| *port != 0).ok_or_else(bad)
}

/// Reads `postgres://`, `postgresql://`, `mysql://`, `mariadb://` and their `jdbc:` forms.
pub(crate) fn parse(raw: &str) -> Result<Url, Error> {
    if raw.is_empty() || raw.len() > MAX_URL_BYTES {
        return Err(bad());
    }
    let rest = raw.get(..5).filter(|head| head.eq_ignore_ascii_case("jdbc:")).map_or(raw, |_| raw.get(5..).unwrap_or(""));
    let parts = fugue_urlpolicy::url_parts(rest).filter(|parts| !parts.host.is_empty()).ok_or_else(bad)?;
    let engine = match parts.scheme.as_str() {
        "postgres" | "postgresql" => Engine::Postgres,
        "mysql" | "mariadb" => Engine::MySql,
        _ => return Err(bad()),
    };
    let host = text(parts.hostname)?;
    let path = text(parts.path)?;
    let database = path.strip_prefix('/').unwrap_or(&path).to_owned();
    if validate_host(&host).is_err() || database.contains('/') {
        return Err(bad());
    }
    let port = port_of(&parts.port, engine)?;
    let (userinfo, query) = fugue_urlpolicy::url_user_and_query(rest);
    let (mut user, mut password) = (String::new(), Zeroizing::new(Vec::new()));
    if let Some(userinfo) = userinfo {
        let (name, secret) = userinfo.split_once(':').unwrap_or((userinfo, ""));
        user = text(fugue_urlpolicy::path_unescape(name).ok_or_else(bad)?)?;
        password = Zeroizing::new(fugue_urlpolicy::path_unescape(secret).ok_or_else(bad)?);
    }
    let raw_query = query;
    let query = Query::read(raw_query);
    check_reading(rest, raw_query)?;
    if user.is_empty() {
        user = text(query.get("user").to_vec())?;
    }
    if password.is_empty() {
        password = Zeroizing::new(query.get("password").to_vec());
    }
    let ssl_mode = tls_mode(&query)?;
    Ok(Url {
        engine,
        host,
        port,
        database,
        user,
        ssl_mode,
        ssl_ca_path: text(query.first(&["sslrootcert", "sslCA"]).to_vec())?,
        ssl_cert_path: text(query.first(&["sslcert", "sslCert"]).to_vec())?,
        ssl_key_path: text(query.first(&["sslkey", "sslKey"]).to_vec())?,
        password,
    })
}
