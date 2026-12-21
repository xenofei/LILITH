//! The owner's words for a job's kind and phase keys (Appendix L "Words"; P4a-R40): one map,
//! which the app's Jobs panel and Home (through `lil-qt`'s `format`) and `lil` both read. A kind
//! or a phase this build doesn't name has none: it shows as it is.

/// A job kind's words, or `None` for a kind this build doesn't name.
pub fn job_kind_word(kind: &str) -> Option<&'static str> {
    match kind {
        "comfy.prompt" => Some("ComfyUI prompt"),
        "comfy.inventory" => Some("ComfyUI inventory"),
        "comfy.install_node" => Some("Node pack install"),
        "test.job" => Some("Test job"),
        "assistant_task" => Some("Director task"),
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
