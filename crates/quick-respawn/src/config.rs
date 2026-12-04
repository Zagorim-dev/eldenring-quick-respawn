//! `quick_respawn.ini` next to the DLL. Parsed on the startup thread only: at launch, then each
//! time the file changes.

use er_respawn::{Effect, Options};

/// Log verbosity, lowest first. `Normal` never logs individual deaths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LogLevel {
    Off,
    Error,
    Normal,
    Verbose,
}

impl LogLevel {
    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "error" | "errors" => Some(Self::Error),
            "normal" | "info" => Some(Self::Normal),
            "verbose" | "debug" => Some(Self::Verbose),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Normal => "normal",
            Self::Verbose => "verbose",
        }
    }

    /// For storing in an atomic.
    pub(crate) fn code(self) -> u8 {
        self as u8
    }

    /// An unknown code is `Normal`.
    pub(crate) fn from_code(code: u8) -> Self {
        [Self::Off, Self::Error, Self::Normal, Self::Verbose]
            .into_iter()
            .find(|level| level.code() == code)
            .unwrap_or(Self::Normal)
    }
}

/// `quick_respawn`: which deaths use the quick respawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Every death uses the game's normal respawn.
    Disabled,
    /// Only deaths with a boss health bar up.
    #[default]
    BossOnly,
    /// Every eligible death.
    Enabled,
}

impl Mode {
    pub(crate) const ALL: [Self; 3] = [Self::Disabled, Self::BossOnly, Self::Enabled];

    /// Also accepts a boolean: `true` = `enabled`, `false` = `disabled`.
    fn parse(value: &str) -> Option<Self> {
        let lower = value.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|mode| mode.name() == lower)
            .or_else(|| parse_bool(value).map(|on| if on { Self::Enabled } else { Self::Disabled }))
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::BossOnly => "boss_only",
            Self::Enabled => "enabled",
        }
    }

    pub(crate) fn is_on(self) -> bool {
        self != Self::Disabled
    }
}

/// The `er-loading` switches. They act only while the screen is fully black.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LoadingLevers {
    /// No 60 fps cap.
    pub(crate) fast_loading: bool,
    /// Map geometry setup in one frame instead of ~70.
    pub(crate) parallel_loading_setup: bool,
    /// Finish the weather fade (up to 15 s).
    pub(crate) fast_weather_transitions: bool,
}

impl Default for LoadingLevers {
    fn default() -> Self {
        Self {
            fast_loading: true,
            parallel_loading_setup: true,
            fast_weather_transitions: true,
        }
    }
}

impl LoadingLevers {
    /// `faster_loading_screens`.
    pub(crate) fn all(on: bool) -> Self {
        Self {
            fast_loading: on,
            parallel_loading_setup: on,
            fast_weather_transitions: on,
        }
    }

    pub(crate) fn any(self) -> bool {
        self.fast_loading || self.parallel_loading_setup || self.fast_weather_transitions
    }
}

/// Must match `default_settings.ini`.
pub(crate) const DEFAULT_EFFECT: Effect = Effect::Black;

/// `respawn_speed`: base values of the timing options; one written in the file replaces its
/// preset value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Speed {
    /// The game's own death timing; only the loading screen is replaced.
    Safe,
    /// Death and stand-up at 2x; a boss's line is not waited for and plays on over the respawn.
    #[default]
    Fast,
    /// Death at 8x, stand-up at 20x; a boss's line is cut.
    Instant,
}

impl Speed {
    pub(crate) const ALL: [Self; 3] = [Self::Safe, Self::Fast, Self::Instant];

    fn parse(value: &str) -> Option<Self> {
        let value = value.to_ascii_lowercase();
        Self::ALL.into_iter().find(|speed| speed.name() == value)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Fast => "fast",
            Self::Instant => "instant",
        }
    }

    pub(crate) fn options(self) -> Options {
        let base = Options {
            effect: DEFAULT_EFFECT,
            ..Options::default()
        };
        match self {
            Self::Safe => Options {
                death_speed: 1.0,
                you_died_seconds: None,
                fast_cover: false,
                fast_uncover: false,
                stand_up_speed: 1.0,
                skip_boss_voice_lines: false,
                cut_boss_voice_lines: false,
                ..base
            },
            Self::Fast => Options {
                death_speed: 2.0,
                you_died_seconds: Some(FAST_YOU_DIED_SECONDS),
                fog_in_seconds: FAST_FOG_SECONDS,
                fast_cover: true,
                fast_uncover: false,
                stand_up_speed: 2.0,
                skip_boss_voice_lines: true,
                cut_boss_voice_lines: false,
                ..base
            },
            Self::Instant => Options {
                death_speed: 8.0,
                you_died_seconds: Some(0.0),
                fog_in_seconds: FAST_FOG_SECONDS,
                fog_out_seconds: FAST_FOG_SECONDS,
                fast_cover: true,
                fast_uncover: true,
                stand_up_speed: 20.0,
                skip_boss_voice_lines: true,
                cut_boss_voice_lines: true,
                ..base
            },
        }
    }
}

/// `fast`: the cover starts once "YOU DIED" has been readable for a moment (the letters take
/// about 1.3 s to appear).
const FAST_YOU_DIED_SECONDS: f32 = 2.0;

/// The fog's time under the faster presets, seconds.
const FAST_FOG_SECONDS: f32 = 0.15;

/// `boss_voice_lines`: what happens to a boss's line at the player's death, as
/// (`skip_boss_voice_lines`, `cut_boss_voice_lines`).
fn parse_voice_lines(value: &str) -> Option<(bool, bool)> {
    match value.to_ascii_lowercase().as_str() {
        "wait" => Some((false, false)),
        "play_on" => Some((true, false)),
        "cut" => Some((true, true)),
        _ => None,
    }
}

/// The `boss_voice_lines` value the options amount to.
fn voice_lines_name(options: &Options) -> &'static str {
    match (options.skip_boss_voice_lines, options.cut_boss_voice_lines) {
        (_, true) => "cut",
        (true, false) => "play_on",
        (false, false) => "wait",
    }
}

/// Settings whose base value comes from `respawn_speed` or `faster_loading_screens`.
const PRESET_KEYS: [&str; 11] = [
    "death_speed",
    "you_died_seconds",
    "fog_in_seconds",
    "fog_out_seconds",
    "boss_voice_lines",
    "fast_cover",
    "fast_uncover",
    "stand_up_speed",
    "fast_loading",
    "parallel_loading_setup",
    "fast_weather_transitions",
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Config {
    /// `respawn.boss_only` follows it.
    pub(crate) quick_respawn: Mode,
    /// The preset `respawn` started from.
    pub(crate) speed: Speed,
    /// [`PRESET_KEYS`] written in the file, in file order.
    pub(crate) overridden: Vec<String>,
    pub(crate) log_level: LogLevel,
    pub(crate) disable_after_crash: bool,
    pub(crate) respawn: Options,
    pub(crate) loading: LoadingLevers,
}

impl Default for Config {
    fn default() -> Self {
        let quick_respawn = Mode::default();
        Self {
            quick_respawn,
            speed: Speed::default(),
            overridden: Vec::new(),
            // So the log a player sends with a report has every respawn and fallback.
            log_level: LogLevel::Verbose,
            disable_after_crash: true,
            respawn: Options {
                boss_only: quick_respawn == Mode::BossOnly,
                ..Speed::default().options()
            },
            loading: LoadingLevers::default(),
        }
    }
}

/// UTF-16 LE without a byte-order mark: the settings are ASCII, so every second byte is 0.
fn looks_utf16le(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(64)];
    head.len() >= 4 && head.len().is_multiple_of(2) && {
        let pairs = head.as_chunks::<2>().0;
        pairs.iter().all(|&[low, high]| high == 0 && low != 0)
    }
}

/// The file's text, whatever editor saved it: UTF-8, UTF-16 (with or without its mark), or a
/// legacy code page, whose non-ASCII characters can only be in comments.
pub(crate) fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| unit(pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ if looks_utf16le(bytes) => utf16(bytes, u16::from_le_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Written when no settings file exists: the main settings only. The others are documented in
/// `ADVANCED-SETTINGS.md`.
const DEFAULT_FILE: &str = include_str!("../default_settings.ini");

pub(crate) fn default_file() -> &'static str {
    DEFAULT_FILE
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// Virtual key of `F1`–`F24`, or `off`. Other keys are refused: the key is read whatever the
/// game's bindings, so a gameplay key would kill the character in normal play.
fn parse_kill_key(value: &str) -> Option<Option<u8>> {
    let value = value.to_ascii_uppercase();
    if value == "OFF" {
        return Some(None);
    }
    let number = value.strip_prefix('F')?;
    if !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Some(0x6f + parse_in(number, 1_u8, 24)?))
}

fn parse_in<T: std::str::FromStr + PartialOrd>(value: &str, low: T, high: T) -> Option<T> {
    value.parse::<T>().ok().filter(|v| *v >= low && *v <= high)
}

/// A time, or `game` to leave the game's own time alone.
fn parse_you_died(value: &str) -> Option<Option<f32>> {
    if value.eq_ignore_ascii_case("game") {
        Some(None)
    } else {
        parse_in(value, 0.0, 10.0).map(Some)
    }
}

/// Why `key`, written in the file, does nothing with the other options; `None` when it applies.
fn unused_reason(key: &str, options: &Options) -> Option<String> {
    let fog_time = matches!(key, "fog_in_seconds" | "fog_out_seconds");
    let fog = matches!(options.effect, Effect::GreyFog | Effect::GoldFog);
    (fog_time && !fog).then(|| {
        format!(
            "only grey_fog and gold_fog use it (respawn_effect = {})",
            options.effect.name()
        )
    })
}

/// What an invalid value of `key` leaves in place when no other line sets it.
fn kept_value(key: &str) -> &'static str {
    match key {
        "quick_respawn" => "it is off (use disabled, boss_only or enabled)",
        "fast_loading" | "parallel_loading_setup" | "fast_weather_transitions" => {
            "keeping the faster_loading_screens value"
        }
        _ if PRESET_KEYS.contains(&key) => "keeping the respawn_speed value",
        _ => "using the default",
    }
}

/// `respawn_speed` and `faster_loading_screens` set the base values first, wherever their lines
/// are; every other line then replaces its value. Bad lines keep the base value and add a note.
pub(crate) fn parse(text: &str) -> (Config, Vec<String>) {
    let mut notes: Vec<(usize, String)> = Vec::new();
    let mut lines = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let number = number + 1;
        let line = raw.split(['#', ';']).next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            notes.push((number, "expected key = value".into()));
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        // The same setting twice: the last valid line wins.
        if let Some(&(first, _, _)) = lines
            .iter()
            .find(|(_, seen, _): &&(usize, String, &str)| *seen == key)
        {
            notes.push((
                number,
                format!("{key} is also set on line {first}; the last valid line wins"),
            ));
        }
        lines.push((number, key, value.trim()));
    }
    // The lines with a valid value, and those without.
    let (mut set, mut rejected) = (Vec::new(), Vec::new());
    let (mut speed, mut all_loading) = (Speed::default(), true);
    for (number, key, value) in &lines {
        let ok = match key.as_str() {
            "respawn_speed" => Speed::parse(value).map(|v| speed = v),
            "faster_loading_screens" => parse_bool(value).map(|v| all_loading = v),
            _ => continue,
        };
        if ok.is_some() {
            set.push((*number, key.clone()));
        } else {
            rejected.push((*number, key.clone(), *value));
        }
    }
    let base = speed.options();
    let mut config = Config {
        speed,
        respawn: base,
        loading: LoadingLevers::all(all_loading),
        ..Config::default()
    };
    for (number, key, value) in lines {
        let r = &mut config.respawn;
        let ok = match key.as_str() {
            "respawn_speed" | "faster_loading_screens" => continue,
            "quick_respawn" => Mode::parse(value).map(|v| config.quick_respawn = v),
            "kill_key" => parse_kill_key(value).map(|v| r.kill_key = v),
            "log_level" => LogLevel::parse(value).map(|v| config.log_level = v),
            "disable_after_crash" => parse_bool(value).map(|v| config.disable_after_crash = v),
            "fast_loading" => parse_bool(value).map(|v| config.loading.fast_loading = v),
            "parallel_loading_setup" => {
                parse_bool(value).map(|v| config.loading.parallel_loading_setup = v)
            }
            "fast_weather_transitions" => {
                parse_bool(value).map(|v| config.loading.fast_weather_transitions = v)
            }
            "choice_without_blackout" => parse_bool(value).map(|v| r.skip_choice_blackout = v),
            "boss_voice_lines" => parse_voice_lines(value).map(|(skip, cut)| {
                r.skip_boss_voice_lines = skip;
                r.cut_boss_voice_lines = cut;
            }),
            "respawn_at_gate" => parse_bool(value).map(|v| r.respawn_at_gate = v),
            "respawn_effect" => Effect::parse(value).map(|v| r.effect = v),
            "fast_cover" => parse_bool(value).map(|v| r.fast_cover = v),
            "fast_uncover" => parse_bool(value).map(|v| r.fast_uncover = v),
            "death_speed" => parse_in(value, 1.0, 8.0).map(|v| r.death_speed = v),
            "fog_in_seconds" => parse_in(value, 0.0, 0.8).map(|v| r.fog_in_seconds = v),
            "fog_out_seconds" => parse_in(value, 0.0, 2.0).map(|v| r.fog_out_seconds = v),
            "you_died_seconds" => parse_you_died(value).map(|v| r.you_died_seconds = v),
            "stand_up_speed" => parse_in(value, 1.0, 20.0).map(|v| r.stand_up_speed = v),
            "fade_in_timeout_ms" => parse_in(value, 0, 4_500).map(|v| r.camera_max_wait_ms = v),
            _ => {
                notes.push((number, format!("unknown setting '{key}'")));
                continue;
            }
        };
        if ok.is_none() {
            // A misspelt "off" must not turn the respawn on.
            if key == "quick_respawn" && !set.iter().any(|(_, seen)| *seen == key) {
                config.quick_respawn = Mode::Disabled;
            }
            rejected.push((number, key, value));
            continue;
        }
        if PRESET_KEYS.contains(&key.as_str()) && !config.overridden.contains(&key) {
            config.overridden.push(key.clone());
        }
        set.push((number, key));
    }
    config.respawn.boss_only = config.quick_respawn == Mode::BossOnly;
    // Only here: the valid line may be below the invalid one.
    for (number, key, value) in rejected {
        let kept = match set.iter().rfind(|(_, seen)| *seen == key) {
            Some((line, _)) => format!("keeping the value of line {line}"),
            None => kept_value(&key).to_owned(),
        };
        notes.push((number, format!("invalid value '{value}' for {key}; {kept}")));
    }
    // Only here: the effect may be set below the options it decides.
    for (number, key) in set {
        if let Some(reason) = unused_reason(&key, &config.respawn) {
            notes.push((number, format!("{key} has no effect: {reason}")));
        }
    }
    notes.sort_by_key(|&(number, _)| number);
    let notes = notes
        .into_iter()
        .map(|(number, note)| format!("line {number}: {note}"))
        .collect();
    (config, notes)
}

/// Log summary: the settings, then what the chosen effect uses of them.
pub(crate) fn describe(config: &Config) -> String {
    let r = &config.respawn;
    let used = r.resolved();
    let kill_key = r
        .kill_key
        .map_or_else(|| "off".to_owned(), |key| format!("F{}", key - 0x6f));
    let overridden = if config.overridden.is_empty() {
        "none".to_owned()
    } else {
        config.overridden.join(",")
    };
    format!(
        "quick_respawn={} respawn_speed={} (overridden: {overridden}) \
         respawn_effect={} fog_in_seconds={} fog_out_seconds={} \
         fast_cover={} fast_uncover={} death_speed={} \
         you_died_seconds={:?} stand_up_speed={} fade_in_timeout_ms={} \
         choice_without_blackout={} boss_voice_lines={} \
         respawn_at_gate={} kill_key={kill_key} \
         disable_after_crash={} fast_loading={} \
         parallel_loading_setup={} fast_weather_transitions={} log_level={}; in effect: \
         cover_in={} cover_out={} fast_cover={} fast_uncover={} death_timed={} stand_up_speed={} \
         skip_voice_lines={} cut_voice_lines={}",
        config.quick_respawn.name(),
        config.speed.name(),
        r.effect.name(),
        r.fog_in_seconds,
        r.fog_out_seconds,
        r.fast_cover,
        r.fast_uncover,
        r.death_speed,
        r.you_died_seconds,
        r.stand_up_speed,
        r.camera_max_wait_ms,
        r.skip_choice_blackout,
        voice_lines_name(r),
        r.respawn_at_gate,
        config.disable_after_crash,
        config.loading.fast_loading,
        config.loading.parallel_loading_setup,
        config.loading.fast_weather_transitions,
        config.log_level.name(),
        used.cover_in_seconds,
        used.cover_out_seconds,
        used.fast_cover,
        used.fast_uncover,
        used.death_timed,
        used.stand_up_speed,
        used.skip_voice_lines,
        used.cut_voice_lines,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use er_respawn::{CAMERA_MAX_WAIT_MS, DEFAULT_BLACK_FADE_SECONDS};

    /// Keys that are not settings: each is reported and changes nothing.
    #[test]
    fn keys_that_are_not_settings_are_reported_and_change_nothing() {
        let keys = [
            "death_timed_cover = false",
            "black_fade_duration = 0.5",
            "skip_boss_voice_lines = false",
            "cut_boss_voice_lines = true",
            "grace_fast_cover = false",
            "grace_fast_uncover = true",
        ];
        for line in keys {
            let (config, notes) = parse(&format!("{line}\n"));
            assert_eq!(config, Config::default(), "{line}");
            assert_eq!(notes.len(), 1, "{line}: {notes:?}");
            assert!(
                notes[0].starts_with("line 1: unknown setting '"),
                "{notes:?}"
            );
        }
        // Beside real settings: those still apply.
        let (config, notes) =
            parse("death_timed_cover = false\nyou_died_seconds = 3\ncut_boss_voice_lines = true\n");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert_eq!(config.respawn.you_died_seconds, Some(3.0));
        assert!(!config.respawn.cut_boss_voice_lines);
        assert_eq!(config.overridden, ["you_died_seconds"]);
    }

    #[test]
    fn a_setting_given_twice_is_noted_and_the_last_valid_line_wins() {
        let (config, notes) =
            parse("respawn_effect = black\nrespawn_effect = gold_fog\nfast_cover = false\n");
        assert_eq!(config.respawn.effect, Effect::GoldFog);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].starts_with("line 2: respawn_effect is also set on line 1;"));
        // An invalid later line keeps the earlier value (not the default effect, to tell the
        // two apart).
        let (config, notes) = parse("respawn_effect = gold_fog\nrespawn_effect = purple\n");
        assert_ne!(DEFAULT_EFFECT, Effect::GoldFog);
        assert_eq!(config.respawn.effect, Effect::GoldFog);
        assert_eq!(notes.len(), 2, "{notes:?}");
    }

    #[test]
    fn an_invalid_line_names_the_valid_line_that_counts() {
        for (text, line) in [
            ("respawn_effect = gold_fog\nrespawn_effect = purple\n", 1),
            ("respawn_effect = purple\nrespawn_effect = gold_fog\n", 2),
            ("quick_respawn = enabled\nquick_respawn = maybe\n", 1),
            ("quick_respawn = maybe\nquick_respawn = enabled\n", 2),
            ("respawn_speed = safe\nrespawn_speed = slow\n", 1),
            ("death_speed = 3\ndeath_speed = 30\n", 1),
        ] {
            let (_, notes) = parse(text);
            let invalid: Vec<_> = notes.iter().filter(|n| n.contains("invalid")).collect();
            assert_eq!(invalid.len(), 1, "{text}: {notes:?}");
            assert!(
                invalid[0].ends_with(&format!("; keeping the value of line {line}")),
                "{text}: {notes:?}"
            );
        }
        // No valid line: what applies instead.
        let (_, notes) = parse("quick_respawn = maybe\n");
        assert!(notes[0].contains("; it is off"), "{notes:?}");
    }

    #[test]
    fn empty_values_and_equals_signs_in_a_value_are_invalid_not_misread() {
        let (config, notes) = parse("respawn_effect =\ndeath_speed = 2=3\nlog_level=error\n");
        assert_eq!(config.respawn.effect, DEFAULT_EFFECT, "default kept");
        assert_eq!(config.log_level, LogLevel::Error, "no spaces needed");
        assert!(notes[0].contains("invalid value '' for respawn_effect; using the default"));
        assert!(
            notes[1]
                .contains("invalid value '2=3' for death_speed; keeping the respawn_speed value"),
            "{notes:?}"
        );
        let (_, notes) = parse("fast_loading = maybe\n");
        assert!(notes[0].ends_with("keeping the faster_loading_screens value"));
    }

    #[test]
    fn utf16_without_its_mark_is_still_read() {
        let text = "respawn_effect = grey_fog\r\n";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&bytes), text);
        let (config, notes) = parse(&decode(&bytes));
        assert_eq!(config.respawn.effect, Effect::GreyFog);
        assert!(notes.is_empty(), "{notes:?}");
        // No NUL bytes: not mistaken for UTF-16.
        assert!(!looks_utf16le(b"respawn_effect = black\r\n"));
        assert!(!looks_utf16le(b"ab"), "too short to tell");
    }

    #[test]
    fn default_file_parses_to_defaults_without_notes() {
        let (config, notes) = parse(default_file());
        assert_eq!(
            config,
            Config::default(),
            "default_settings.ini and Config::default() must agree: a missing line falls back \
             to Config::default()"
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.log_level, LogLevel::Verbose, "detail for reports");
        assert!(default_file().contains("log_level = verbose"));
        assert_eq!(
            config.respawn.black_fade_seconds,
            DEFAULT_BLACK_FADE_SECONDS
        );
        assert_eq!(config.respawn.camera_max_wait_ms, CAMERA_MAX_WAIT_MS);
        assert_eq!(
            config.respawn.effect,
            Effect::Black,
            "the black fade is the default"
        );
        for effect in Effect::ALL {
            assert!(
                default_file().contains(effect.name()),
                "{effect:?} documented"
            );
        }
    }

    #[test]
    fn every_effect_is_accepted_by_name() {
        for effect in Effect::ALL {
            let (config, notes) = parse(&format!("respawn_effect = {}\n", effect.name()));
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(config.respawn.effect, effect);
        }
        let (config, notes) = parse("respawn_effect = Gold_Fog\n");
        assert!(notes.is_empty());
        assert_eq!(config.respawn.effect, Effect::GoldFog);
        let (config, notes) = parse("respawn_effect = fog\n");
        assert_eq!(notes.len(), 1, "ambiguous: {notes:?}");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn any_editor_encoding_decodes_to_the_same_settings() {
        let text = "quick_respawn = disabled\n";
        let utf16 = |bom: u16, swap: bool| -> Vec<u8> {
            std::iter::once(bom)
                .chain(text.encode_utf16())
                .flat_map(|unit| {
                    if swap {
                        unit.to_be_bytes()
                    } else {
                        unit.to_le_bytes()
                    }
                })
                .collect()
        };
        for bytes in [
            text.as_bytes().to_vec(),
            [&[0xef, 0xbb, 0xbf][..], text.as_bytes()].concat(),
            utf16(0xfeff, false),
            utf16(0xfeff, true),
            b"# d\xe9sactiv\xe9\nquick_respawn = disabled\n".to_vec(),
        ] {
            let (config, notes) = parse(&decode(&bytes));
            assert!(notes.is_empty(), "{bytes:?}: {notes:?}");
            assert_eq!(config.quick_respawn, Mode::Disabled, "{bytes:?}");
        }
    }

    #[test]
    fn quick_respawn_takes_three_modes_or_a_boolean_and_anything_else_is_off() {
        assert_eq!(Config::default().quick_respawn, Mode::BossOnly);
        assert!(Config::default().respawn.boss_only, "boss_only by default");
        // Any other value is off, whatever it was meant to be.
        for value in ["disable", "flase", "bosses", ""] {
            let (config, notes) = parse(&format!("quick_respawn = {value}\n"));
            assert_eq!(notes.len(), 1, "{value}: {notes:?}");
            assert!(notes[0].contains("; it is off"), "{notes:?}");
            assert_eq!(config.quick_respawn, Mode::Disabled, "{value}");
            assert!(!config.respawn.boss_only, "{value}");
        }
        // Beside a valid line, the valid one counts, in either order.
        for text in [
            "quick_respawn = enabled\nquick_respawn = maybe\n",
            "quick_respawn = maybe\nquick_respawn = enabled\n",
        ] {
            assert_eq!(parse(text).0.quick_respawn, Mode::Enabled, "{text}");
        }
        let (config, _) = parse("respawn_effect = black\n");
        assert_eq!(config.quick_respawn, Mode::BossOnly, "no line: the default");
        for (value, mode) in [
            ("disabled", Mode::Disabled),
            ("boss_only", Mode::BossOnly),
            ("Boss_Only", Mode::BossOnly),
            ("enabled", Mode::Enabled),
            ("true", Mode::Enabled),
            ("on", Mode::Enabled),
            ("false", Mode::Disabled),
            ("0", Mode::Disabled),
        ] {
            let (config, notes) = parse(&format!("quick_respawn = {value}\n"));
            assert!(notes.is_empty(), "{value}: {notes:?}");
            assert_eq!(config.quick_respawn, mode, "{value}");
            assert_eq!(config.respawn.boss_only, mode == Mode::BossOnly, "{value}");
            assert!(
                describe(&config).starts_with(&format!("quick_respawn={} ", mode.name())),
                "{value}"
            );
        }
        for mode in Mode::ALL {
            assert!(default_file().contains(mode.name()), "{mode:?} documented");
        }
    }

    #[test]
    fn values_comments_and_case_are_accepted() {
        let (config, notes) = parse(
            "Quick_Respawn = Disabled ; trailing\nLOG_LEVEL=Verbose\nstand_up_speed = 3 # x\n\
             fade_in_timeout_ms=0\nchoice_without_blackout = off\ndisable_after_crash=0\n",
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.quick_respawn, Mode::Disabled);
        assert_eq!(config.log_level, LogLevel::Verbose);
        assert_eq!(config.respawn.stand_up_speed, 3.0);
        assert_eq!(config.respawn.camera_max_wait_ms, 0);
        assert!(!config.respawn.skip_choice_blackout);
        assert!(!config.disable_after_crash);
    }

    #[test]
    fn fog_times_are_read_for_the_fogs_and_noted_otherwise() {
        let (config, notes) =
            parse("respawn_effect = grey_fog\nfog_in_seconds = 0.5\nfog_out_seconds = 1.5\n");
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.respawn.fog_in_seconds, 0.5);
        assert_eq!(config.respawn.fog_out_seconds, 1.5);
        // Set above the effect that makes them unused: noted with their own line.
        let (_, notes) = parse("fog_in_seconds = 0.5\nrespawn_effect = grace\n");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].starts_with("line 1: fog_in_seconds has no effect"));
        let (config, notes) = parse("fog_in_seconds = 0.9\nfog_out_seconds = -1\n");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn fast_options_and_the_death_settings_work_with_every_effect() {
        for effect in Effect::ALL {
            let (config, notes) = parse(&format!(
                "respawn_effect = {}\nfast_cover = true\nfast_uncover = true\n\
                 you_died_seconds = 1\ndeath_speed = 3\n",
                effect.name()
            ));
            assert!(notes.is_empty(), "{effect:?}: {notes:?}");
            let used = config.respawn.resolved();
            assert!(used.fast_cover && used.fast_uncover, "{effect:?}");
            assert!(used.death_timed, "{effect:?}");
            assert_eq!(used.death_speed, 3.0);
        }
        // Defaults left in the file are never noted as unused; only the repeated key is.
        let (_, notes) = parse(&format!("{DEFAULT_FILE}respawn_effect = black\n"));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("respawn_effect is also set"), "{notes:?}");
        // The death speed applies with the game's own "YOU DIED" time too.
        let (config, notes) = parse("you_died_seconds = game\ndeath_speed = 3\n");
        assert!(notes.is_empty(), "{notes:?}");
        let used = config.respawn.resolved();
        assert!(!used.death_timed);
        assert_eq!(used.death_speed, 3.0);
    }

    #[test]
    fn death_speed_is_read_within_its_range() {
        let defaults = Config::default().respawn;
        assert_eq!(defaults.death_speed, 2.0);
        assert_eq!(defaults.you_died_seconds, Some(2.0));
        let (config, notes) = parse("death_speed = 3\n");
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.respawn.death_speed, 3.0);
        let (config, notes) = parse("death_speed = 10\n");
        assert_eq!(notes.len(), 1);
        assert_eq!(config.respawn.death_speed, 2.0);
    }

    #[test]
    fn bad_lines_keep_defaults_and_note_their_line() {
        let (config, notes) = parse(
            "death_speed = 0.9\nfade_in_timeout_ms = -1\nlog_level = loud\nmystery = 1\n\
             nonsense\nenabled = false\n",
        );
        assert_eq!(config, Config::default());
        assert_eq!(notes.len(), 6, "{notes:?}");
        assert!(notes[4].starts_with("line 5:"), "{notes:?}");
        assert!(notes[5].contains("unknown setting 'enabled'"), "{notes:?}");
        let (config, _) = parse("you_died_seconds = 11\nstand_up_speed = 0.5\n");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn loading_levers_default_on_and_switch_independently() {
        let defaults = Config::default().loading;
        assert!(
            defaults.fast_loading
                && defaults.parallel_loading_setup
                && defaults.fast_weather_transitions
        );
        let (config, notes) = parse(
            "fast_loading = false\nparallel_loading_setup = no\nfast_weather_transitions = off\n",
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!config.loading.any());
        assert!(
            config.quick_respawn.is_on(),
            "quick respawn keeps its own switch"
        );
        let (config, _) = parse("quick_respawn = disabled\n");
        assert!(
            config.loading.any(),
            "loading levers do not follow quick_respawn"
        );
        let (config, _) = parse("fast_weather_transitions = false\n");
        assert!(config.loading.fast_loading && !config.loading.fast_weather_transitions);
        let (config, notes) = parse("fast_loading = maybe\n");
        assert!(config.loading.fast_loading);
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn the_summary_shows_what_the_effect_uses() {
        let (config, _) =
            parse("respawn_effect = black\nstand_up_speed = 5\nfast_uncover = true\n");
        let line = describe(&config);
        assert!(line.contains("respawn_effect=black"), "{line}");
        assert!(line.contains("death_timed=true"), "{line}");
        assert!(line.contains("in effect: cover_in=0.12"), "{line}");
        assert!(
            line.contains("fast_uncover=true death_timed=true stand_up_speed=5"),
            "{line}"
        );
        assert!(line.contains(" boss_voice_lines=play_on "), "{line}");
        assert!(
            line.ends_with("skip_voice_lines=true cut_voice_lines=false"),
            "{line}"
        );
        assert!(
            line.contains("respawn_speed=fast (overridden: stand_up_speed,fast_uncover)"),
            "{line}"
        );
    }

    #[test]
    fn each_preset_sets_its_documented_values() {
        // (death-timed, death speed, YOU DIED, fast cover, fast uncover, stand-up used,
        // line skipped, line cut, fog in, fog out)
        let expected = [
            (
                Speed::Safe,
                (false, 1.0, None, false, false, 1.0, false, false, 0.55, 0.9),
            ),
            (
                Speed::Fast,
                (
                    true,
                    2.0,
                    Some(2.0),
                    true,
                    false,
                    2.0,
                    true,
                    false,
                    0.15,
                    0.9,
                ),
            ),
            (
                Speed::Instant,
                (
                    true,
                    8.0,
                    Some(0.0),
                    true,
                    true,
                    20.0,
                    true,
                    true,
                    0.15,
                    0.15,
                ),
            ),
        ];
        for (speed, values) in expected {
            let (config, notes) = parse(&format!("respawn_speed = {}\n", speed.name()));
            assert!(notes.is_empty(), "{speed:?}: {notes:?}");
            assert_eq!(config.speed, speed);
            assert!(config.overridden.is_empty());
            let r = config.respawn;
            let used = r.resolved();
            assert_eq!(
                (
                    used.death_timed,
                    used.death_speed,
                    used.you_died_seconds,
                    used.fast_cover,
                    used.fast_uncover,
                    used.stand_up_speed,
                    used.skip_voice_lines,
                    used.cut_voice_lines,
                    r.fog_in_seconds,
                    r.fog_out_seconds,
                ),
                values,
                "{speed:?}"
            );
            // Everything else is left at its default.
            let defaults = Options {
                effect: DEFAULT_EFFECT,
                ..Options::default()
            };
            assert_eq!(
                (
                    r.effect,
                    r.black_fade_seconds,
                    r.camera_max_wait_ms,
                    r.skip_choice_blackout,
                    r.respawn_at_gate,
                ),
                (
                    defaults.effect,
                    defaults.black_fade_seconds,
                    defaults.camera_max_wait_ms,
                    defaults.skip_choice_blackout,
                    defaults.respawn_at_gate,
                ),
                "{speed:?}"
            );
        }
        assert_eq!(Config::default().speed, Speed::Fast, "fast is the default");
        assert_eq!(
            Config::default().respawn,
            Options {
                boss_only: true,
                ..Speed::Fast.options()
            }
        );
        let (config, notes) = parse("respawn_speed = slow\n");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn written_settings_replace_the_preset_wherever_the_preset_line_is() {
        let below = parse("respawn_speed = safe\nstand_up_speed = 4\ndeath_speed = 3\n");
        let above = parse("stand_up_speed = 4\ndeath_speed = 3\nrespawn_speed = safe\n");
        assert_eq!(below.0, above.0);
        assert!(below.1.is_empty() && above.1.is_empty(), "{below:?}");
        let config = below.0;
        assert_eq!(config.speed, Speed::Safe);
        assert_eq!(config.respawn.stand_up_speed, 4.0);
        assert_eq!(config.respawn.death_speed, 3.0);
        assert_eq!(config.respawn.you_died_seconds, None, "still safe's");
        assert_eq!(config.overridden, ["stand_up_speed", "death_speed"]);
        // Settings no preset decides are never listed as overridden.
        let (config, _) = parse("respawn_effect = black\nrespawn_at_gate = true\n");
        assert!(config.overridden.is_empty());
    }

    #[test]
    fn you_died_seconds_can_leave_the_game_time_alone() {
        let (config, notes) = parse("you_died_seconds = game\n");
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.respawn.you_died_seconds, None);
        let (config, _) = parse("respawn_speed = safe\nyou_died_seconds = 3.8\n");
        assert_eq!(config.respawn.you_died_seconds, Some(3.8));
        let (config, notes) = parse("respawn_speed = safe\nyou_died_seconds = never\n");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(config.respawn.you_died_seconds, None, "safe's value kept");
    }

    #[test]
    fn faster_loading_screens_switches_all_three_and_each_can_be_set_alone() {
        let (config, notes) = parse("faster_loading_screens = false\n");
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!config.loading.any());
        let (config, _) = parse("fast_loading = true\nfaster_loading_screens = false\n");
        assert_eq!(
            config.loading,
            LoadingLevers {
                fast_loading: true,
                parallel_loading_setup: false,
                fast_weather_transitions: false,
            }
        );
        let (config, _) = parse("faster_loading_screens = true\nparallel_loading_setup = off\n");
        assert!(config.loading.fast_loading && !config.loading.parallel_loading_setup);
        let (config, _) = parse("faster_loading_screens = false\nquick_respawn = enabled\n");
        assert_eq!(
            config.quick_respawn,
            Mode::Enabled,
            "independent of quick respawn"
        );
    }

    #[test]
    fn the_default_file_lists_only_the_main_settings() {
        let main = [
            "quick_respawn",
            "kill_key",
            "respawn_effect",
            "respawn_speed",
            "respawn_at_gate",
            "faster_loading_screens",
            "log_level",
        ];
        let written: Vec<&str> = default_file()
            .lines()
            .map(|line| line.split('#').next().unwrap_or("").trim())
            .filter(|line| !line.is_empty())
            .filter_map(|line| line.split_once('=').map(|(key, _)| key.trim()))
            .collect();
        assert_eq!(written, main);
        assert!(default_file().contains("respawn_speed = fast"));
        for speed in Speed::ALL {
            assert!(
                default_file().contains(speed.name()),
                "{speed:?} documented"
            );
        }
    }

    #[test]
    fn the_training_key_is_opt_in_and_invalid_bindings_leave_it_off() {
        assert_eq!(parse("").0.respawn.kill_key, None);
        assert_eq!(parse(default_file()).0.respawn.kill_key, None);
        for (value, expected) in [
            ("f8", Some(0x77)),
            ("F1", Some(0x70)),
            ("F24", Some(0x87)),
            ("OFF", None),
        ] {
            let (config, notes) = parse(&format!("kill_key = {value}"));
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(config.respawn.kill_key, expected);
        }
        assert!(describe(&parse("kill_key = f8").0).contains(" kill_key=F8 "));
        assert!(describe(&parse("").0).contains(" kill_key=off "));
        // Anything but a function key is refused.
        for value in ["F0", "F25", "F+1", "Ctrl+F8", "F", "W", "z", "0", ""] {
            let (config, notes) = parse(&format!("kill_key = {value}"));
            assert_eq!(config.respawn.kill_key, None);
            assert_eq!(notes.len(), 1);
            assert!(notes[0].contains("invalid value"));
        }
    }

    #[test]
    fn every_advanced_setting_is_documented_and_read() {
        let doc = include_str!("../../../ADVANCED-SETTINGS.md");
        let text = include_str!("../../../packaging/ADVANCED-SETTINGS.txt");
        for key in PRESET_KEYS.iter().chain(&[
            "fade_in_timeout_ms",
            "choice_without_blackout",
            "disable_after_crash",
        ]) {
            assert!(doc.contains(&format!("| `{key}` |")), "{key} documented");
            assert!(
                text.contains(&format!("\n{key} = ")),
                "{key} in the zip's text"
            );
            let (_, notes) = parse(&format!("{key} = ?\n"));
            assert!(
                notes.iter().all(|note| !note.contains("unknown setting")),
                "{key} read: {notes:?}"
            );
        }
    }

    #[test]
    fn settings_that_do_nothing_with_the_preset_are_noted() {
        // Whatever the value, the preset's own and the usual one included.
        for value in ["0.3", "0.15", "0.55"] {
            let (_, notes) = parse(&format!("respawn_speed = fast\nfog_in_seconds = {value}\n"));
            assert_eq!(notes.len(), 1, "{value}: {notes:?}");
            assert!(
                notes[0].starts_with("line 2: fog_in_seconds has no effect"),
                "{notes:?}"
            );
        }
        // Useful with the preset: no note.
        for text in [
            "respawn_speed = safe\ndeath_speed = 3\n",
            "respawn_speed = fast\nboss_voice_lines = wait\n",
            "respawn_speed = safe\nboss_voice_lines = cut\n",
            "respawn_speed = instant\nboss_voice_lines = play_on\n",
        ] {
            let (_, notes) = parse(text);
            assert!(notes.is_empty(), "{text}: {notes:?}");
        }
    }

    #[test]
    fn respawn_at_gate_is_off_by_default_and_works_with_every_effect() {
        assert!(!Config::default().respawn.respawn_at_gate);
        assert!(
            default_file().contains("respawn_at_gate = false"),
            "the written settings file lists it, off"
        );
        for effect in Effect::ALL {
            let (config, notes) = parse(&format!(
                "respawn_effect = {}\nrespawn_at_gate = true\n",
                effect.name()
            ));
            assert!(config.respawn.resolved().respawn_at_gate, "{effect:?}");
            assert!(notes.is_empty(), "{effect:?}: {notes:?}");
        }
        let (config, notes) = parse("respawn_at_gate = maybe\n");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(!config.respawn.respawn_at_gate);
    }

    #[test]
    fn boss_voice_lines_wins_over_every_preset_and_changes_nothing_else() {
        // The default preset (fast) does not wait for the line; the library's own default waits.
        assert!(Config::default().respawn.skip_boss_voice_lines);
        assert!(!Config::default().respawn.cut_boss_voice_lines);
        assert!(!Options::default().skip_boss_voice_lines);
        for speed in Speed::ALL {
            for effect in Effect::ALL {
                for (value, skip, cut) in [
                    ("wait", false, false),
                    ("play_on", true, false),
                    ("cut", true, true),
                ] {
                    let (config, notes) = parse(&format!(
                        "respawn_speed = {}\nrespawn_effect = {}\nboss_voice_lines = {value}\n",
                        speed.name(),
                        effect.name()
                    ));
                    let at = format!("{speed:?} {effect:?} {value}");
                    assert!(notes.is_empty(), "{at}: {notes:?}");
                    let used = config.respawn.resolved();
                    assert_eq!(used.skip_voice_lines, skip, "{at}");
                    assert_eq!(used.cut_voice_lines, cut, "{at}");
                    assert!(
                        describe(&config).contains(&format!(" boss_voice_lines={value} ")),
                        "{at}"
                    );
                    // Every other option keeps the preset's value.
                    let preset = Options {
                        effect,
                        boss_only: true,
                        ..speed.options()
                    };
                    assert_eq!(
                        Options {
                            skip_boss_voice_lines: preset.skip_boss_voice_lines,
                            cut_boss_voice_lines: preset.cut_boss_voice_lines,
                            ..config.respawn
                        },
                        preset,
                        "{at}"
                    );
                    let preset_used = preset.resolved();
                    assert_eq!(
                        (
                            used.fast_cover,
                            used.fast_uncover,
                            used.death_timed,
                            used.stand_up_speed
                        ),
                        (
                            preset_used.fast_cover,
                            preset_used.fast_uncover,
                            preset_used.death_timed,
                            preset_used.stand_up_speed
                        ),
                        "{at}"
                    );
                }
            }
        }
        // fast cover written alone does not skip the line.
        let (config, notes) = parse("respawn_speed = safe\nfast_cover = true\n");
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!config.respawn.resolved().skip_voice_lines);
    }

    #[test]
    fn boss_voice_lines_takes_its_three_values_under_every_preset() {
        for (value, skip, cut) in [
            ("wait", false, false),
            ("play_on", true, false),
            ("Cut", true, true),
        ] {
            for speed in Speed::ALL {
                let (config, notes) = parse(&format!(
                    "respawn_speed = {}\nboss_voice_lines = {value}\n",
                    speed.name()
                ));
                assert!(notes.is_empty(), "{value}: {notes:?}");
                let used = config.respawn.resolved();
                assert_eq!((used.skip_voice_lines, used.cut_voice_lines), (skip, cut));
                assert_eq!(config.overridden, ["boss_voice_lines"]);
            }
        }
        let (config, notes) = parse("respawn_speed = safe\nboss_voice_lines = mute\n");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(!config.respawn.resolved().skip_voice_lines, "safe's value");
    }

    #[test]
    fn written_cover_times_are_used_under_every_preset() {
        for speed in Speed::ALL {
            let (config, notes) = parse(&format!(
                "respawn_speed = {}\nrespawn_effect = gold_fog\nfog_in_seconds = 0.6\n\
                 fog_out_seconds = 1.2\n",
                speed.name()
            ));
            assert!(notes.is_empty(), "{speed:?}: {notes:?}");
            let used = config.respawn.resolved();
            assert_eq!((used.cover_in_seconds, used.cover_out_seconds), (0.6, 1.2));
            // The black fade has one time.
            let (config, _) = parse(&format!("respawn_speed = {}\n", speed.name()));
            let used = config.respawn.resolved();
            assert_eq!(
                (used.cover_in_seconds, used.cover_out_seconds),
                (DEFAULT_BLACK_FADE_SECONDS, DEFAULT_BLACK_FADE_SECONDS)
            );
        }
    }

    #[test]
    fn a_written_setting_wins_over_the_fast_options() {
        let (config, notes) = parse(
            "respawn_speed = instant\nstand_up_speed = 3\nyou_died_seconds = 2\n\
             boss_voice_lines = wait\n",
        );
        assert!(notes.is_empty(), "{notes:?}");
        let used = config.respawn.resolved();
        assert!(used.fast_cover && used.fast_uncover, "instant's own");
        assert_eq!(used.stand_up_speed, 3.0);
        assert_eq!(used.cover_after_letters_ms, 2_000);
        assert!(!used.skip_voice_lines && !used.cut_voice_lines);
    }

    #[test]
    fn levels_are_ordered_for_filtering() {
        assert!(LogLevel::Off < LogLevel::Error);
        assert!(LogLevel::Error < LogLevel::Normal);
        assert!(LogLevel::Normal < LogLevel::Verbose);
        for level in [
            LogLevel::Off,
            LogLevel::Error,
            LogLevel::Normal,
            LogLevel::Verbose,
        ] {
            assert_eq!(LogLevel::parse(level.name()), Some(level));
        }
    }
}
