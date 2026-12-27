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

    fn flag(&self, names: &[&str], word: &str) -> bool {
        names.iter().any(|name| self.get(name).eq_ignore_ascii_case(word.as_bytes()))
    }
}

/// The spellings of libpq and of MySQL. The "try, then fall back" modes and every unknown value
/// mean `require`: never a silent fall back to plaintext.
fn ssl_mode_of(value: &str) -> SslMode {
    match lower(value).as_str() {
        "disable" | "disabled" => SslMode::Disable,
        "verify-ca" | "verify_ca" => SslMode::VerifyCa,
        "verify-full" | "verify_identity" | "verify-identity" => SslMode::VerifyFull,
        _ => SslMode::Require,
    }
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
    let query = Query::read(query);
    if user.is_empty() {
        user = text(query.get("user").to_vec())?;
    }
    if password.is_empty() {
        password = Zeroizing::new(query.get("password").to_vec());
    }
    let mode = query.first(&["sslmode", "ssl-mode", "sslMode"]);
    let ssl_mode = if !mode.is_empty() {
        Some(ssl_mode_of(&String::from_utf8_lossy(mode)))
    } else if query.flag(&["useSSL", "ssl"], "false") {
        Some(SslMode::Disable)
    } else if query.flag(&["useSSL", "ssl"], "true") {
        Some(SslMode::Require)
    } else {
        None
    };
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
