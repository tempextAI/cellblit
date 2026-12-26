//! Program Resume Protocol escape sequences (OSC 7577, revision 0.6).
//!
//! A terminal supporting OSC 7577 provides a per-pane secret token in
//! `OSC7577_TOKEN`. The application reports the command that restores it after
//! a terminal restart, signed with a SHA-256 MAC over `<body>:<token>`; the
//! token itself is never emitted on the wire.

use super::status::push_base64;
use std::fmt::{self, Write as _};

/// Protocol revision implemented by this module.
pub const PROGRAM_RESUME_REVISION: &str = "0.6";

/// OSC 7577 prefix: `ESC ] 7577 ;`.
pub const PROGRAM_RESUME_PREFIX: &str = "\x1b]7577;";

/// String terminator (ST) for OSC 7577: `ESC \`.
pub const PROGRAM_RESUME_SUFFIX: &str = "\x1b\\";

/// Largest OSC 7577 sequence accepted by every conforming terminal, in bytes.
pub const PROGRAM_RESUME_MAX_BYTES: usize = 2048;

/// Most `argv` elements allowed in one OSC 7577 report.
pub const PROGRAM_RESUME_MAX_ARGV: usize = 64;

/// Validation error for an OSC 7577 [`ProgramResume`] report.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProgramResumeError {
    /// The terminal's `OSC7577_TOKEN` was empty.
    EmptyToken,
    /// `pid` was zero.
    ZeroPid,
    /// `time` (Unix epoch seconds) was zero.
    ZeroTime,
    /// A non-clear report had an empty `argv`.
    EmptyArgv,
    /// `argv` exceeded [`PROGRAM_RESUME_MAX_ARGV`] elements.
    TooManyArgs,
    /// `clear` was set together with non-empty `argv`.
    ArgvWithClear,
    /// `clear` was set together with a non-empty `cwd`.
    CwdWithClear,
    /// `argv[0]` was empty, started with `-`, or was a relative path.
    InvalidCommand,
    /// `cwd` was not an absolute path.
    RelativeCwd,
    /// An `argv` element or `cwd` contained a C0, DEL, or C1 control character.
    ControlCharacter,
    /// The encoded sequence exceeded [`PROGRAM_RESUME_MAX_BYTES`].
    SequenceTooLong,
}

impl fmt::Display for ProgramResumeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::EmptyToken => "program resume token must not be empty",
            Self::ZeroPid => "program resume pid must be non-zero",
            Self::ZeroTime => "program resume timestamp must be non-zero",
            Self::EmptyArgv => "program resume argv must not be empty",
            Self::TooManyArgs => "program resume argv exceeds 64 elements",
            Self::ArgvWithClear => "program resume clear must not include argv",
            Self::CwdWithClear => "program resume clear must not include cwd",
            Self::InvalidCommand => {
                "program resume command must be a bare name or absolute path not starting with '-'"
            }
            Self::RelativeCwd => "program resume cwd must be an absolute path",
            Self::ControlCharacter => "program resume text must not contain control characters",
            Self::SequenceTooLong => "program resume sequence exceeds 2048 bytes",
        };
        f.write_str(message)
    }
}

impl std::error::Error for ProgramResumeError {}

/// One OSC 7577 Program Resume Protocol report (`argv` and optional `cwd`, or
/// `clear`).
///
/// [`Debug`] intentionally omits `token` so logs never disclose the terminal's
/// `OSC7577_TOKEN`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ProgramResume<'a> {
    /// Secret token supplied by the terminal in `OSC7577_TOKEN`.
    pub token: &'a str,
    /// Process identifier of the reporting program.
    pub pid: u32,
    /// Seconds since the Unix epoch.
    pub time: u64,
    /// Command and arguments to restore; empty when `clear` is true.
    pub argv: &'a [&'a str],
    /// Optional absolute working directory; empty omits `cwd`.
    pub cwd: &'a str,
    /// Emit `clear=1` to remove the terminal's stored resume record.
    pub clear: bool,
}

impl fmt::Debug for ProgramResume<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProgramResume")
            .field("token", &"<redacted>")
            .field("pid", &self.pid)
            .field("time", &self.time)
            .field("argv", &self.argv)
            .field("cwd", &self.cwd)
            .field("clear", &self.clear)
            .finish()
    }
}

fn contains_control_char(text: &str) -> bool {
    text.chars().any(|ch| {
        let code = ch as u32;
        code <= 0x1F || code == 0x7F || (0x80..=0x9F).contains(&code)
    })
}

fn is_absolute_resume_path(path: &str) -> bool {
    #[cfg(not(windows))]
    {
        path.starts_with('/')
    }
    #[cfg(windows)]
    {
        let bytes = path.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/')
        {
            return true;
        }
        if let Some(rest) = path.strip_prefix("\\\\")
            && let Some(sep) = rest.find('\\')
        {
            return sep > 0 && rest.len() > sep + 1;
        }
        false
    }
}

fn is_valid_resume_command(command: &str) -> bool {
    let bytes = command.as_bytes();
    if bytes.is_empty() || bytes[0] == b'-' {
        return false;
    }
    let has_separator = command.contains(['/', '\\']);
    let has_drive_colon = bytes.len() >= 2 && bytes[1] == b':';
    let bare = !has_separator && !has_drive_colon;
    bare || is_absolute_resume_path(command)
}

const fn base64_encoded_len(byte_len: usize) -> usize {
    byte_len.div_ceil(3).saturating_mul(4)
}

const fn decimal_len_u64(mut value: u64) -> usize {
    let mut digits = 1usize;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

fn encoded_sequence_len(report: &ProgramResume<'_>) -> usize {
    // `\x1b]7577;pid=<pid>:time=<time>...:mac=<64-hex>\x1b\\`
    let base = PROGRAM_RESUME_PREFIX.len()
        + "pid=".len()
        + decimal_len_u64(u64::from(report.pid))
        + ":time=".len()
        + decimal_len_u64(report.time)
        + ":mac=".len()
        + 64
        + PROGRAM_RESUME_SUFFIX.len();
    if report.clear {
        return base + ":clear=1".len();
    }
    let mut len = base + ":argv=".len() + report.argv.len().saturating_sub(1);
    for element in report.argv {
        len = len.saturating_add(base64_encoded_len(element.len()));
    }
    if !report.cwd.is_empty() {
        len = len
            .saturating_add(":cwd=".len())
            .saturating_add(base64_encoded_len(report.cwd.len()));
    }
    len
}

/// Validate one OSC 7577 report against revision 0.6 rules.
///
/// # Errors
///
/// Returns [`ProgramResumeError`] when any field violates OSC 7577 limits.
pub fn validate_program_resume(report: &ProgramResume<'_>) -> Result<(), ProgramResumeError> {
    if report.token.is_empty() {
        return Err(ProgramResumeError::EmptyToken);
    }
    if report.pid == 0 {
        return Err(ProgramResumeError::ZeroPid);
    }
    if report.time == 0 {
        return Err(ProgramResumeError::ZeroTime);
    }
    if report.clear {
        if !report.argv.is_empty() {
            return Err(ProgramResumeError::ArgvWithClear);
        }
        if !report.cwd.is_empty() {
            return Err(ProgramResumeError::CwdWithClear);
        }
    } else {
        if report.argv.is_empty() {
            return Err(ProgramResumeError::EmptyArgv);
        }
        if report.argv.len() > PROGRAM_RESUME_MAX_ARGV {
            return Err(ProgramResumeError::TooManyArgs);
        }
        for element in report.argv {
            if element.len() > PROGRAM_RESUME_MAX_BYTES {
                return Err(ProgramResumeError::SequenceTooLong);
            }
            if contains_control_char(element) {
                return Err(ProgramResumeError::ControlCharacter);
            }
        }
        if !is_valid_resume_command(report.argv[0]) {
            return Err(ProgramResumeError::InvalidCommand);
        }
        if !report.cwd.is_empty() {
            if report.cwd.len() > PROGRAM_RESUME_MAX_BYTES {
                return Err(ProgramResumeError::SequenceTooLong);
            }
            if contains_control_char(report.cwd) {
                return Err(ProgramResumeError::ControlCharacter);
            }
            if !is_absolute_resume_path(report.cwd) {
                return Err(ProgramResumeError::RelativeCwd);
            }
        }
    }
    if encoded_sequence_len(report) > PROGRAM_RESUME_MAX_BYTES {
        return Err(ProgramResumeError::SequenceTooLong);
    }
    Ok(())
}

/// Build one OSC 7577 report sequence: `ESC ] 7577 ; ... :mac=<hex> ST`.
///
/// Computes the protocol MAC as lowercase hex `SHA-256(<body> ":" <token>)`.
/// The secret token is never written into the returned string.
///
/// # Errors
///
/// Returns [`ProgramResumeError`] if validation fails.
pub fn program_resume_report(report: &ProgramResume<'_>) -> Result<String, ProgramResumeError> {
    validate_program_resume(report)?;
    let expected_len = encoded_sequence_len(report);
    let mut out = String::with_capacity(expected_len);
    out.push_str(PROGRAM_RESUME_PREFIX);
    let body_start = out.len();
    let _ = write!(out, "pid={}:time={}", report.pid, report.time);
    if report.clear {
        out.push_str(":clear=1");
    } else {
        for (index, element) in report.argv.iter().enumerate() {
            out.push_str(if index == 0 { ":argv=" } else { "," });
            push_base64(&mut out, element.as_bytes());
        }
        if !report.cwd.is_empty() {
            out.push_str(":cwd=");
            push_base64(&mut out, report.cwd.as_bytes());
        }
    }
    let body = &out[body_start..];
    let mut mac_input = Vec::with_capacity(body.len() + 1 + report.token.len());
    mac_input.extend_from_slice(body.as_bytes());
    mac_input.push(b':');
    mac_input.extend_from_slice(report.token.as_bytes());
    let digest = sha256(&mac_input);
    // Clear the transient buffer holding the secret token before dropping it.
    mac_input.fill(0);
    out.push_str(":mac=");
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out.push_str(PROGRAM_RESUME_SUFFIX);
    Ok(out)
}

/// Build one OSC 7577 `clear=1` sequence removing the terminal's stored record.
///
/// # Errors
///
/// Returns [`ProgramResumeError`] if `token`, `pid`, or `time` is invalid.
pub fn program_resume_clear(
    token: &str,
    pid: u32,
    time: u64,
) -> Result<String, ProgramResumeError> {
    program_resume_report(&ProgramResume {
        token,
        pid,
        time,
        argv: &[],
        cwd: "",
        clear: true,
    })
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

pub(crate) fn sha256(input: &[u8]) -> [u8; 32] {
    let mut state = [
        0x6a09_e667_u32,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut message = Vec::with_capacity(input.len() + 72);
    message.extend_from_slice(input);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut words = [0_u32; 64];
        for (index, chunk) in block.as_chunks::<4>().0.iter().take(16).enumerate() {
            words[index] = u32::from_be_bytes(*chunk);
        }
        for index in 16..64 {
            let s0 = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let s1 = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(s0)
                .wrapping_add(words[index - 7])
                .wrapping_add(s1);
        }
        let mut work = state;
        for (index, &constant) in SHA256_K.iter().enumerate() {
            let s1 = work[4].rotate_right(6) ^ work[4].rotate_right(11) ^ work[4].rotate_right(25);
            let ch = (work[4] & work[5]) ^ (!work[4] & work[6]);
            let temp1 = work[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(constant)
                .wrapping_add(words[index]);
            let s0 = work[0].rotate_right(2) ^ work[0].rotate_right(13) ^ work[0].rotate_right(22);
            let maj = (work[0] & work[1]) ^ (work[0] & work[2]) ^ (work[1] & work[2]);
            let temp2 = s0.wrapping_add(maj);
            work = [
                temp1.wrapping_add(temp2),
                work[0],
                work[1],
                work[2],
                work[3].wrapping_add(temp1),
                work[4],
                work[5],
                work[6],
            ];
        }
        for (target, value) in state.iter_mut().zip(work) {
            *target = target.wrapping_add(value);
        }
    }
    message.fill(0);
    let mut digest = [0_u8; 32];
    for (index, value) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&value.to_be_bytes());
    }
    digest
}
