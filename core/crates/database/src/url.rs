//! Reading a connection URL on the host, so that its password never makes a round trip through a
//! client. No error here holds any part of the URL.

use fugue_platform::errcode::{Code, Error};
use zeroize::Zeroizing;

use crate::model::{Engine, SslMode, MAX_URL_BYTES};
use crate::validate::{lower, validate_host};

/// A parameter whose name holds one of these words says something about TLS.
const TLS_WORDS: [&str; 7] = ["ssl", "tls", "cert", "verify", "trust", "unauthorized", "encrypt"];
/// The TLS parameters that are read as a mode or a flag, in any ASCII case.
const MODE_NAMES: [&str; 7] = ["sslmode", "ssl-mode", "useSSL", "ssl", "tls", "requireSSL", "verifyServerCertificate"];
/// The TLS parameters that name a file: the CA, the certificate and the key. Each list starts with
/// Go's spellings; the last is MySQL's own, which Go takes and drops.
const CA_NAMES: [&str; 3] = ["sslrootcert", "sslCA", "ssl-ca"];
const CERT_NAMES: [&str; 3] = ["sslcert", "sslCert", "ssl-cert"];
const KEY_NAMES: [&str; 3] = ["sslkey", "sslKey", "ssl-key"];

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

    /// Every value said under one of `names`, in any ASCII case of them.
    fn all<'a>(&'a self, names: &'a [&str]) -> impl Iterator<Item = &'a [u8]> {
        let named = |found: &[u8]| names.iter().any(|name| found.eq_ignore_ascii_case(name.as_bytes()));
        self.0.iter().filter(move |(found, value)| named(found) && !value.is_empty()).map(|(_, value)| value.as_slice())
    }

    /// The one file the values of `names` name, empty for none. Two that differ are refused.
    fn file(&self, names: &[&str]) -> Result<String, Error> {
        let mut said = self.all(names);
        let first = said.next().unwrap_or(&[]);
        if said.any(|other| other != first) {
            return Err(bad());
        }
        text(first.to_vec())
    }

    /// Whether an `ssl` pair is what pgjdbc takes for yes: `true` or nothing.
    fn pgjdbc_ssl(&self) -> bool {
        let yes = |value: &[u8]| value.is_empty() || value.eq_ignore_ascii_case(b"true");
        self.0.iter().any(|(name, value)| name.eq_ignore_ascii_case(b"ssl") && yes(value.trim_ascii()))
    }

    /// Whether some value of `names` is `true` and whether some is `false`; no other is known.
    fn said(&self, names: &[&str]) -> Result<[bool; 2], Error> {
        let mut said = [false, false];
        for value in self.all(names).map(<[u8]>::trim_ascii) {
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
        "require" | "required" | "prefer" | "preferred" | "allow" | "no-verify" => Ok(SslMode::Require),
        "verify-ca" | "verify_ca" => Ok(SslMode::VerifyCa),
        "verify-full" | "verify_identity" | "verify-identity" => Ok(SslMode::VerifyFull),
        _ => Err(bad()),
    }
}

/// Takes one more mode word; two that differ are refused.
fn say(mode: &mut Option<SslMode>, word: &[u8]) -> Result<(), Error> {
    let one = ssl_mode_of(&String::from_utf8_lossy(word))?;
    if mode.replace(one).is_some_and(|other| other != one) {
        return Err(bad());
    }
    Ok(())
}

/// The mode the TLS parameters ask for together. Where they disagree the URL is refused, so that
/// nothing is read as weaker than it says. `jdbc_postgres` is a `jdbc:postgresql:` URL.
fn tls_mode(query: &Query, engine: Engine, jdbc_postgres: bool) -> Result<Option<SslMode>, Error> {
    let mut mode = None;
    for value in query.all(&["sslmode", "ssl-mode"]) {
        say(&mut mode, value.trim_ascii())?;
    }
    let [mut on, mut off] = query.said(&["useSSL"])?;
    // `tls` is go-sql-driver's: in a MySQL URL `true` checks the certificate and the host name,
    // `skip-verify` and `preferred` ask for TLS without that.
    let (mysql, mut checked) = (engine == Engine::MySql, false);
    for value in query.all(&["tls"]).map(<[u8]>::trim_ascii) {
        let is = |word: &str| value.eq_ignore_ascii_case(word.as_bytes());
        if is("false") {
            off = true;
        } else if is("true") || (mysql && (is("skip-verify") || is("preferred"))) {
            on = true;
            checked |= mysql && is("true");
        } else {
            return Err(bad());
        }
    }
    // `ssl` takes a flag or a mode word.
    for value in query.all(&["ssl"]).map(<[u8]>::trim_ascii) {
        match (value.eq_ignore_ascii_case(b"true"), value.eq_ignore_ascii_case(b"false")) {
            (true, _) => on = true,
            (_, true) => off = true,
            _ => say(&mut mode, value)?,
        }
    }
    // `requireSSL=false` says only that TLS is not required.
    let [required, _] = query.said(&["requireSSL"])?;
    // pgjdbc reads `ssl`, `ssl=` and `ssl=true` as verify-full where no `sslmode` is given.
    let full = jdbc_postgres && query.pgjdbc_ssl();
    on |= required || full;
    let [verify, _] = query.said(&["verifyServerCertificate"])?;
    // A flag that says no beside anything that says yes: a flag, or a mode other than `disable`.
    if off && (on || verify || mode.is_some_and(|mode| mode != SslMode::Disable)) {
        return Err(bad());
    }
    match mode {
        Some(SslMode::Disable) if on || verify => Err(bad()),
        // The strongest mode: no other word said beside it makes it weaker.
        _ if checked => Ok(Some(SslMode::VerifyFull)),
        Some(mode) if verify => Ok(Some(mode.max(SslMode::VerifyCa))),
        Some(mode) => Ok(Some(mode)),
        None if full => Ok(Some(SslMode::VerifyFull)),
        None if verify => Ok(Some(SslMode::VerifyCa)),
        None if on => Ok(Some(SslMode::Require)),
        None => Ok(off.then_some(SslMode::Disable)),
    }
}

/// Whether `text` holds a word about TLS, in any ASCII case.
fn speaks_tls(text: &[u8]) -> bool {
    TLS_WORDS.iter().any(|word| text.windows(word.len()).any(|found| found.eq_ignore_ascii_case(word.as_bytes())))
}

/// Refuses a parameter that speaks of TLS and is not read: `sslaccept`, `ssl_mode`,
/// `ssl_verify_cert`, `trustServerCertificate` and whatever a driver adds next.
fn check_names(query: &Query) -> Result<(), Error> {
    let read = |name: &[u8]| {
        MODE_NAMES.iter().any(|known| name.eq_ignore_ascii_case(known.as_bytes()))
            || [CA_NAMES, CERT_NAMES, KEY_NAMES].as_flattened().iter().any(|known| name == known.as_bytes())
    };
    if query.0.iter().any(|(name, _)| speaks_tls(name) && !read(name)) {
        return Err(bad());
    }
    Ok(())
}

/// `text` with every escape that can be read decoded, so that none hides a name. It may hold the
/// password.
fn readable(text: &str) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len()));
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let digits = tail.get(..2).filter(|_| byte == b'%').filter(|two| two.iter().all(u8::is_ascii_hexdigit));
        let escaped = digits.and_then(|two| std::str::from_utf8(two).ok()).and_then(|two| u8::from_str_radix(two, 16).ok());
        out.push(escaped.unwrap_or(byte));
        rest = if escaped.is_some() { tail.get(2..).unwrap_or_default() } else { tail };
    }
    out
}

/// Refuses what would be read as less than it says: an `@` behind the authority, which an
/// unencoded password leaves there, and TLS named in a fragment or in a parameter that does not
/// decode. The `user` and `password` parameters may hold an `@`.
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
    // A `#` in a value starts a fragment, and what follows it is read by nobody here.
    let lost = rest.split_once('#').is_some_and(|(_, fragment)| speaks_tls(&readable(fragment)));
    if lost || query.split('&').any(|pair| dropped(pair) && speaks_tls(&readable(pair))) {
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
    check_names(&query)?;
    let jdbc_postgres = rest.len() != raw.len() && engine == Engine::Postgres;
    let ssl_mode = tls_mode(&query, engine, jdbc_postgres)?;
    Ok(Url {
        engine,
        host,
        port,
        database,
        user,
        ssl_mode,
        ssl_ca_path: query.file(&CA_NAMES)?,
        ssl_cert_path: query.file(&CERT_NAMES)?,
        ssl_key_path: query.file(&KEY_NAMES)?,
        password,
    })
}
