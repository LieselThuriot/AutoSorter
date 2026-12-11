//! Pure AniDB UDP API request encoding and response parsing.
//!
//! See <https://wiki.anidb.net/UDP_API_Definition>.

use crate::domain::media::AnimeFileInfo;

use super::AniDbError;

pub const PROTOCOL_VERSION: u32 = 3;

/// File mask: aid, eid, gid, lid | source, audio codec list, video codec, video resolution |
/// length in seconds, aired date | mylist state, mylist viewed, mylist viewdate.
pub const FILE_FMASK: &str = "78006A28B0";
/// Anime mask: total eps, highest epno, year, type | romaji, kanji, english name |
/// epno, ep english name, ep romaji name, ep kanji name | group name, group short name.
pub const FILE_AMASK: &str = "F0E0F0C0";
/// `fid` plus one field per set mask bit, in mask order.
const FILE_FIELD_COUNT: usize = 27;

pub mod code {
    pub const LOGIN_ACCEPTED: u16 = 200;
    pub const LOGIN_ACCEPTED_NEW_VERSION: u16 = 201;
    pub const LOGGED_OUT: u16 = 203;
    pub const MYLIST_ENTRY_ADDED: u16 = 210;
    pub const FILE: u16 = 220;
    pub const PONG: u16 = 300;
    pub const FILE_ALREADY_IN_MYLIST: u16 = 310;
    pub const MYLIST_ENTRY_EDITED: u16 = 311;
    pub const NO_SUCH_FILE: u16 = 320;
    pub const NOT_LOGGED_IN: u16 = 403;
    pub const NO_SUCH_MYLIST_ENTRY: u16 = 411;
    pub const LOGIN_FAILED: u16 = 500;
    pub const LOGIN_FIRST: u16 = 501;
    pub const ACCESS_DENIED: u16 = 502;
    pub const CLIENT_VERSION_OUTDATED: u16 = 503;
    pub const CLIENT_BANNED: u16 = 504;
    pub const ILLEGAL_INPUT: u16 = 505;
    pub const INVALID_SESSION: u16 = 506;
    pub const BANNED: u16 = 555;
    pub const UNKNOWN_COMMAND: u16 = 598;
}

/// A request before session/tag are appended.
#[derive(Clone, PartialEq, Eq)]
pub struct Command {
    pub name: &'static str,
    pub params: Vec<(&'static str, String)>,
    pub requires_session: bool,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.redacted())
    }
}

impl Command {
    pub fn auth(user: &str, pass: &str, client: &str, clientver: u32) -> Self {
        Self {
            name: "AUTH",
            params: vec![
                ("user", user.to_string()),
                ("pass", pass.to_string()),
                ("protover", PROTOCOL_VERSION.to_string()),
                ("client", client.to_string()),
                ("clientver", clientver.to_string()),
                ("enc", "UTF8".to_string()),
            ],
            requires_session: false,
        }
    }

    pub fn logout() -> Self {
        Self {
            name: "LOGOUT",
            params: Vec::new(),
            requires_session: true,
        }
    }

    pub fn ping() -> Self {
        Self {
            name: "PING",
            params: Vec::new(),
            requires_session: false,
        }
    }

    pub fn file_by_hash(size: u64, ed2k: &str) -> Self {
        Self {
            name: "FILE",
            params: vec![
                ("size", size.to_string()),
                ("ed2k", ed2k.to_ascii_lowercase()),
                ("fmask", FILE_FMASK.to_string()),
                ("amask", FILE_AMASK.to_string()),
            ],
            requires_session: true,
        }
    }

    pub fn mylist_add(size: u64, ed2k: &str, state: u8, viewed: bool, edit: bool) -> Self {
        Self {
            name: "MYLISTADD",
            params: vec![
                ("size", size.to_string()),
                ("ed2k", ed2k.to_ascii_lowercase()),
                ("state", state.to_string()),
                ("viewed", u8::from(viewed).to_string()),
                ("edit", u8::from(edit).to_string()),
            ],
            requires_session: true,
        }
    }

    /// Wire form. Contains the password for AUTH: never log this.
    pub fn encode(&self, session: Option<&str>, tag: &str) -> String {
        self.encode_with(session, tag, false)
    }

    /// Log-safe form with secrets masked.
    pub fn redacted(&self) -> String {
        self.encode_with(Some("***"), "-", true)
    }

    fn encode_with(&self, session: Option<&str>, tag: &str, redact: bool) -> String {
        let mut parts: Vec<String> = self
            .params
            .iter()
            .map(|(k, v)| {
                if redact && (*k == "pass" || *k == "s") {
                    format!("{k}=***")
                } else {
                    format!("{k}={}", escape_value(v))
                }
            })
            .collect();
        if self.requires_session {
            if let Some(s) = session {
                parts.push(format!("s={}", if redact { "***" } else { s }));
            }
        }
        parts.push(format!("tag={tag}"));
        format!("{} {}", self.name, parts.join("&"))
    }
}

/// Values are HTML-form encoded as per the spec (`&` → `&amp;`, newline → `<br />`).
pub fn escape_value(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace("\r\n", "<br />")
        .replace('\n', "<br />")
}

/// Decodes a single data field (after splitting on `|`).
pub fn unescape_field(v: &str) -> String {
    v.replace("<br />", "\n").replace('`', "'")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// `None` for untagged replies (some server errors are sent without tag).
    pub tag: Option<String>,
    pub code: u16,
    /// Remainder of the first line after the code.
    pub message: String,
    /// Lines after the first one, undecoded.
    pub data: Vec<String>,
}

pub fn parse_response(raw: &str) -> Result<Response, AniDbError> {
    let raw = raw.trim_end_matches(['\n', '\r', '\0']);
    let mut lines = raw.split('\n');
    let first = lines.next().unwrap_or_default().trim_end_matches('\r');
    let data = lines
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();

    let (head, rest) = split_token(first);
    let (tag, code_str, message) = if is_code(head) {
        (None, head, rest)
    } else {
        let (code_str, message) = split_token(rest);
        (Some(head.to_string()), code_str, message)
    };
    let code = if is_code(code_str) {
        code_str
            .parse::<u16>()
            .map_err(|_| AniDbError::Parse("invalid return code".into()))?
    } else {
        return Err(AniDbError::Parse("missing return code".into()));
    };
    Ok(Response {
        tag,
        code,
        message: message.to_string(),
        data,
    })
}

fn split_token(s: &str) -> (&str, &str) {
    match s.split_once(' ') {
        Some((a, b)) => (a, b),
        None => (s, ""),
    }
}

fn is_code(s: &str) -> bool {
    s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit())
}

/// Session key from a 200/201 AUTH reply: `200 {session} LOGIN ACCEPTED`.
pub fn parse_session(resp: &Response) -> Result<String, AniDbError> {
    let (session, _) = split_token(&resp.message);
    if session.is_empty() || !session.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(AniDbError::Parse("missing session key".into()));
    }
    Ok(session.to_string())
}

/// Maps protocol-level error codes common to all commands.
pub fn check_common_errors(resp: &Response) -> Result<(), AniDbError> {
    match resp.code {
        code::LOGIN_FAILED => Err(AniDbError::AuthFailed),
        code::CLIENT_VERSION_OUTDATED => Err(AniDbError::ClientOutdated),
        code::CLIENT_BANNED => Err(AniDbError::ClientBanned(
            resp.message
                .split_once(" - ")
                .map(|(_, r)| r.to_string())
                .unwrap_or_default(),
        )),
        code::ILLEGAL_INPUT => Err(AniDbError::IllegalInput),
        code::ACCESS_DENIED => Err(AniDbError::AccessDenied),
        code::BANNED => Err(AniDbError::Banned(
            resp.data.first().cloned().unwrap_or_default(),
        )),
        code::UNKNOWN_COMMAND => Err(AniDbError::UnknownCommand),
        c if (600..700).contains(&c) => Err(AniDbError::Server {
            code: c,
            message: resp.message.clone(),
        }),
        _ => Ok(()),
    }
}

/// Parsed `220 FILE` reply for [`FILE_FMASK`] / [`FILE_AMASK`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileInfo {
    pub fid: u64,
    pub aid: u64,
    pub eid: u64,
    pub gid: u64,
    /// 0 when not in MyList.
    pub lid: u64,
    pub source: String,
    /// Audio codecs (the field is a `'`-separated list).
    pub audio_codecs: Vec<String>,
    pub video_codec: String,
    pub video_resolution: String,
    pub length_seconds: Option<u64>,
    pub aired_date: Option<u64>,
    pub mylist_state: Option<u8>,
    pub mylist_viewed: Option<bool>,
    pub mylist_viewdate: Option<u64>,
    pub anime_total_episodes: Option<u32>,
    pub anime_highest_episode: Option<u32>,
    pub year: String,
    pub anime_type: String,
    pub romaji_name: String,
    pub kanji_name: String,
    pub english_name: String,
    /// e.g. "01", "S1", "C2".
    pub epno: String,
    pub episode_english: String,
    pub episode_romaji: String,
    pub episode_kanji: String,
    pub group_name: String,
    pub group_short_name: String,
}

impl FileInfo {
    /// `crc32` comes from local hashing (lowercase hex).
    pub fn to_anime_file_info(&self, crc32: &str) -> AnimeFileInfo {
        AnimeFileInfo {
            romaji: self.romaji_name.clone(),
            english: self.english_name.clone(),
            epno: self.epno.clone(),
            episode_english: self.episode_english.clone(),
            group_name: self.group_name.clone(),
            source: self.source.clone(),
            video_resolution: self.video_resolution.clone(),
            video_codec: format_video_codec(&self.video_codec),
            crc32: crc32.to_ascii_lowercase(),
        }
    }
}

/// Shortens verbose AniDB codec names (legacy `FormatVideoCodec`).
pub fn format_video_codec(vc: &str) -> String {
    match vc {
        "DivX UNK" => "DivX",
        "DivX5 (also DivX6)" => "DivX5/6",
        "RealVideo Other" | "RealVideo 9/10 (also RV40)" => "RealVideo",
        "MS MP4x (also WMV1/2)" => "MS MP4x",
        "WMV9 (also WMV3)" => "WMV9",
        other => other,
    }
    .to_string()
}

pub fn parse_file(resp: &Response) -> Result<FileInfo, AniDbError> {
    if resp.code == code::NO_SUCH_FILE {
        return Err(AniDbError::NotFound);
    }
    if resp.code != code::FILE {
        return Err(unexpected(resp));
    }
    let line = resp
        .data
        .first()
        .ok_or_else(|| AniDbError::Parse("FILE reply without data".into()))?;
    let raw: Vec<&str> = line.split('|').collect();
    if raw.len() != FILE_FIELD_COUNT {
        return Err(AniDbError::Parse(format!(
            "FILE reply has {} fields, expected {FILE_FIELD_COUNT}",
            raw.len()
        )));
    }
    let s = |i: usize| unescape_field(raw[i]);
    Ok(FileInfo {
        fid: req_num(raw[0], "fid")?,
        aid: req_num(raw[1], "aid")?,
        eid: req_num(raw[2], "eid")?,
        gid: opt_num(raw[3]).unwrap_or(0),
        lid: opt_num(raw[4]).unwrap_or(0),
        source: s(5),
        audio_codecs: raw[6]
            .split('\'')
            .filter(|c| !c.is_empty())
            .map(unescape_field)
            .collect(),
        video_codec: s(7),
        video_resolution: s(8),
        length_seconds: opt_num(raw[9]),
        aired_date: opt_num(raw[10]).filter(|&d| d != 0),
        mylist_state: opt_num(raw[11]),
        mylist_viewed: opt_num::<u8>(raw[12]).map(|v| v != 0),
        mylist_viewdate: opt_num(raw[13]).filter(|&d| d != 0),
        anime_total_episodes: opt_num(raw[14]),
        anime_highest_episode: opt_num(raw[15]),
        year: s(16),
        anime_type: s(17),
        romaji_name: s(18),
        kanji_name: s(19),
        english_name: s(20),
        epno: s(21),
        episode_english: s(22),
        episode_romaji: s(23),
        episode_kanji: s(24),
        group_name: s(25),
        group_short_name: s(26),
    })
}

fn req_num(v: &str, name: &str) -> Result<u64, AniDbError> {
    v.parse()
        .map_err(|_| AniDbError::Parse(format!("invalid {name}")))
}

fn opt_num<T: std::str::FromStr>(v: &str) -> Option<T> {
    v.trim().parse().ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MyListAddOutcome {
    Added {
        lid: u64,
    },
    /// 310: the file was already in MyList; left untouched.
    AlreadyInList {
        lid: Option<u64>,
    },
    /// 311 after retrying with `edit=1`.
    Updated,
}

pub fn parse_mylist_add(resp: &Response) -> Result<MyListAddOutcome, AniDbError> {
    let first_num = || {
        resp.data
            .first()
            .and_then(|l| l.split('|').next())
            .and_then(opt_num::<u64>)
    };
    match resp.code {
        code::MYLIST_ENTRY_ADDED => Ok(MyListAddOutcome::Added {
            lid: first_num().unwrap_or(0),
        }),
        code::FILE_ALREADY_IN_MYLIST => Ok(MyListAddOutcome::AlreadyInList { lid: first_num() }),
        code::MYLIST_ENTRY_EDITED => Ok(MyListAddOutcome::Updated),
        code::NO_SUCH_FILE | code::NO_SUCH_MYLIST_ENTRY => Err(AniDbError::NotFound),
        _ => Err(unexpected(resp)),
    }
}

pub fn unexpected(resp: &Response) -> AniDbError {
    if let Err(e) = check_common_errors(resp) {
        return e;
    }
    AniDbError::Unexpected {
        code: resp.code,
        message: resp.message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE_220: &str = "t7 220 FILE\n312498|4688|69260|4243|0|DVD|AAC'AC3|H264/AVC|1280x720|1440|1214006400|||0|26|26|2008-2008|TV Series|Toradora!|とらドラ！|Toradora!|01|Tiger and Dragon|Tora to Ryuuji|虎と竜|Frostii|Frostii`s Subs\n";

    #[test]
    fn auth_200_and_201() {
        let r = parse_response("a1 200 ABcd12 LOGIN ACCEPTED\n").unwrap();
        assert_eq!(r.tag.as_deref(), Some("a1"));
        assert_eq!(r.code, 200);
        assert_eq!(parse_session(&r).unwrap(), "ABcd12");
        let r = parse_response("a2 201 xYz99 LOGIN ACCEPTED - NEW VERSION AVAILABLE").unwrap();
        assert_eq!(r.code, code::LOGIN_ACCEPTED_NEW_VERSION);
        assert_eq!(parse_session(&r).unwrap(), "xYz99");
    }

    #[test]
    fn file_220_field_order() {
        let r = parse_response(FILE_220).unwrap();
        let f = parse_file(&r).unwrap();
        assert_eq!(
            (f.fid, f.aid, f.eid, f.gid, f.lid),
            (312498, 4688, 69260, 4243, 0)
        );
        assert_eq!(f.source, "DVD");
        assert_eq!(f.audio_codecs, vec!["AAC", "AC3"]);
        assert_eq!(f.video_codec, "H264/AVC");
        assert_eq!(f.video_resolution, "1280x720");
        assert_eq!(f.length_seconds, Some(1440));
        assert_eq!(f.aired_date, Some(1214006400));
        assert_eq!(f.mylist_state, None);
        assert_eq!(f.mylist_viewed, None);
        assert_eq!(f.anime_total_episodes, Some(26));
        assert_eq!(f.year, "2008-2008");
        assert_eq!(f.anime_type, "TV Series");
        assert_eq!(f.romaji_name, "Toradora!");
        assert_eq!(f.kanji_name, "とらドラ！");
        assert_eq!(f.english_name, "Toradora!");
        assert_eq!(f.epno, "01");
        assert_eq!(f.episode_english, "Tiger and Dragon");
        assert_eq!(f.group_name, "Frostii");
        assert_eq!(f.group_short_name, "Frostii's Subs");

        let info = f.to_anime_file_info("ABCDEF01");
        assert_eq!(info.crc32, "abcdef01");
        assert_eq!(info.video_codec, "H264/AVC");
        assert_eq!(info.epno, "01");
    }

    #[test]
    fn file_special_episode_and_escapes() {
        let raw = "t1 220 FILE\n1|2|3|0|9|www|||640x480|||||||||Movie|A<br />B|||S1|It`s||||";
        let f = parse_file(&parse_response(raw).unwrap()).unwrap();
        assert_eq!(f.epno, "S1");
        assert_eq!(f.lid, 9);
        assert_eq!(f.romaji_name, "A\nB");
        assert_eq!(f.episode_english, "It's");
        assert!(f.audio_codecs.is_empty());
    }

    #[test]
    fn file_bad_field_count() {
        let r = parse_response("t1 220 FILE\n1|2|3").unwrap();
        assert!(matches!(parse_file(&r), Err(AniDbError::Parse(_))));
    }

    #[test]
    fn file_320_not_found() {
        let r = parse_response("t1 320 NO SUCH FILE").unwrap();
        assert_eq!(parse_file(&r), Err(AniDbError::NotFound));
    }

    #[test]
    fn mylistadd_codes() {
        let r = parse_response("t1 210 MYLIST ENTRY ADDED\n12345").unwrap();
        assert_eq!(
            parse_mylist_add(&r),
            Ok(MyListAddOutcome::Added { lid: 12345 })
        );
        let r = parse_response(
            "t2 310 FILE ALREADY IN MYLIST\n777|312498|69260|4688|4243|1214006400|1|0||||",
        )
        .unwrap();
        assert_eq!(
            parse_mylist_add(&r),
            Ok(MyListAddOutcome::AlreadyInList { lid: Some(777) })
        );
        let r = parse_response("t3 311 MYLIST ENTRY EDITED\n1").unwrap();
        assert_eq!(parse_mylist_add(&r), Ok(MyListAddOutcome::Updated));
        let r = parse_response("t4 320 NO SUCH FILE").unwrap();
        assert_eq!(parse_mylist_add(&r), Err(AniDbError::NotFound));
    }

    #[test]
    fn error_codes() {
        let e = |s: &str| check_common_errors(&parse_response(s).unwrap());
        assert_eq!(e("t 500 LOGIN FAILED"), Err(AniDbError::AuthFailed));
        assert_eq!(e("t 501 LOGIN FIRST"), Ok(()));
        assert_eq!(e("t 506 INVALID SESSION"), Ok(()));
        assert_eq!(
            e("t 555 BANNED\nflooding"),
            Err(AniDbError::Banned("flooding".into()))
        );
        assert_eq!(
            e("t 503 CLIENT VERSION OUTDATED"),
            Err(AniDbError::ClientOutdated)
        );
        assert_eq!(
            e("t 504 CLIENT BANNED - old"),
            Err(AniDbError::ClientBanned("old".into()))
        );
        assert_eq!(
            e("t 505 ILLEGAL INPUT OR ACCESS DENIED"),
            Err(AniDbError::IllegalInput)
        );
        assert!(matches!(
            e("602 SERVER BUSY"),
            Err(AniDbError::Server { code: 602, .. })
        ));
    }

    #[test]
    fn untagged_response() {
        let r = parse_response("604 TIMEOUT - DELAY AND RESUBMIT").unwrap();
        assert_eq!(r.tag, None);
        assert_eq!(r.code, 604);
        assert!(parse_response("garbage").is_err());
    }

    #[test]
    fn encode_and_redact() {
        let c = Command::auth("me", "p&ss", "anidbmini", 1);
        let wire = c.encode(None, "a1");
        assert_eq!(
            wire,
            "AUTH user=me&pass=p&amp;ss&protover=3&client=anidbmini&clientver=1&enc=UTF8&tag=a1"
        );
        let red = format!("{c:?}");
        assert!(!red.contains("p&amp;ss") && !red.contains("p&ss"));
        let f = Command::file_by_hash(10, "ABC").encode(Some("sess"), "t2");
        assert_eq!(
            f,
            "FILE size=10&ed2k=abc&fmask=78006A28B0&amask=F0E0F0C0&s=sess&tag=t2"
        );
        assert!(!Command::file_by_hash(10, "a").redacted().contains("sess"));
        let m = Command::mylist_add(1, "x", 1, true, false).encode(Some("s1"), "t");
        assert_eq!(
            m,
            "MYLISTADD size=1&ed2k=x&state=1&viewed=1&edit=0&s=s1&tag=t"
        );
    }
}
