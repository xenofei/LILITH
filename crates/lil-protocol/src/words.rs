//! Plain words the core, the apps and `lil` share for the owner (APP-146): how long something
//! has taken and how many there are, said the same way in a toast and in a diagnostics finding;
//! and the words for a job's kind and phase keys (Appendix L "Words"; P4a-R40): one map, which
//! the app's Jobs panel and Home (through `lil-qt`'s `format`) and `lil` both read. A kind or a
//! phase this build doesn't name has none: it shows as it is.

/// `n` with the noun that fits it: "1 orphan", "2 orphans", "0 orphans".
pub fn counted(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// "is" for one, "are" for any other count.
pub fn is_are(n: usize) -> &'static str {
    if n == 1 { "is" } else { "are" }
}

/// `secs` as "45 s", "3 min 4 s" or "1 h 5 min".
pub fn elapsed_text(secs: i64) -> String {
    let s = secs.max(0);
    match s {
        0..60 => format!("{s} s"),
        60..3600 if s % 60 == 0 => format!("{} min", s / 60),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ if (s % 3600) / 60 == 0 => format!("{} h", s / 3600),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// A job kind's words, or `None` for a kind this build doesn't name.
pub fn job_kind_word(kind: &str) -> Option<&'static str> {
    match kind {
        "comfy.prompt" => Some("ComfyUI prompt"),
        "comfy.inventory" => Some("ComfyUI inventory"),
        "comfy.install_node" => Some("Node pack install"),
        "test.job" => Some("Test job"),
        "assistant_task" => Some("Director task"),
        "image.generate" => Some("Pictures"),
        "image.finish" => Some("Finish a picture"),
        "backup.run" => Some("Backup"),
        "backup.restore" => Some("Restore from backup"),
        "integrity.run" => Some("Integrity check"),
        _ => None,
    }
}

/// A job phase key's words, or `None` for one this build doesn't name (a phase that is words
/// already, as the integrity check's, shows as it is).
pub fn job_phase_word(phase: &str) -> Option<&'static str> {
    match phase {
        // ComfyUI's prompts.
        "loading_models" => Some("Loading models"),
        "encoding" => Some("Encoding"),
        "sampling" => Some("Sampling"),
        "decoding" => Some("Decoding"),
        "saving" => Some("Saving"),
        "ingesting" => Some("Bringing in the outputs"),
        "other" => Some("Working"),
        // A backup run's (Appendix L "Words").
        "staging" => Some("Getting ready"),
        "backup" => Some("Backing up files"),
        "second pass" => Some("Catching files that changed"),
        "retention" => Some("Removing old backups"),
        "check" => Some("Checking the backups"),
        // A restore's.
        "restore" => Some("Restoring files"),
        "verify" => Some("Checking restored files"),
        "overlay" => Some("Putting local data in place"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: APP-146
    fn elapsed_reads_seconds_minutes_and_hours() {
        assert_eq!(elapsed_text(0), "0 s");
        assert_eq!(elapsed_text(45), "45 s");
        assert_eq!(elapsed_text(184), "3 min 4 s");
        assert_eq!(elapsed_text(120), "2 min");
        assert_eq!(elapsed_text(3900), "1 h 5 min");
        assert_eq!(elapsed_text(7200), "2 h");
    }

    #[test] // spec: APP-146
    fn a_count_takes_the_noun_that_fits_it() {
        assert_eq!(counted(1, "orphan", "orphans"), "1 orphan");
        assert_eq!(counted(2, "orphan", "orphans"), "2 orphans");
        assert_eq!(counted(0, "orphan", "orphans"), "0 orphans");
        assert_eq!(is_are(1), "is");
        assert_eq!(is_are(3), "are");
    }

    #[test] // spec: APP-133
    fn an_unknown_kind_or_phase_has_no_words() {
        assert_eq!(job_kind_word("backup.run"), Some("Backup"));
        assert_eq!(job_kind_word("x.unknown"), None);
        assert_eq!(
            job_phase_word("second pass"),
            Some("Catching files that changed")
        );
        assert_eq!(job_phase_word("sampling"), Some("Sampling"));
        assert_eq!(job_phase_word("Checking sealed files and databases"), None);
    }
}
