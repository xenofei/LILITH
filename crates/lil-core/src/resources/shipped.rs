//! The resources that come with LILITH ([`super::ResourceScope::Shipped`]; PFP-R9): resource
//! files compiled into the core, which nothing changes or deletes.

use std::sync::LazyLock;

use super::Resource;

/// The files, each a whole resource file.
const FILES: [&str; 2] = [
    include_str!("../../profiles/anima.json"),
    include_str!("../../profiles/qwen_image_2_1_turbo.json"),
];

static SHIPPED: LazyLock<Vec<Resource>> = LazyLock::new(|| {
    FILES
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect()
});

/// The shipped resources of `kind`.
pub(super) fn of_kind(kind: &str) -> impl Iterator<Item = &'static Resource> {
    SHIPPED.iter().filter(move |r| r.kind == kind)
}

#[cfg(test)]
mod tests {
    use lil_schema::model_profile::ModelProfile;

    use super::*;

    /// A file that doesn't parse would be left out without a word, so each is read here.
    #[test] // spec: CORE-174, IMG-099
    fn every_shipped_file_is_a_resource_and_every_profile_has_its_shape() {
        assert_eq!(SHIPPED.len(), FILES.len());
        for profile in of_kind("model_profile") {
            let read = ModelProfile::parse(&profile.data).unwrap();
            assert!(read.add_ons.is_empty(), "a shipped profile names none");
            assert_eq!(read.licence.flags, ["non_commercial"]);
        }
    }

    /// Only a comparison's verdict fills `best_for` (AI-259).
    #[test] // spec: AI-259, IMG-112, IMG-189
    fn qwen_is_best_for_objects_and_anima_for_nothing_yet() {
        let best_for = |id: &str| {
            let profile = of_kind("model_profile").find(|r| r.id == id).unwrap();
            ModelProfile::parse(&profile.data).unwrap().best_for
        };
        assert_eq!(best_for("anima"), [""; 0]);
        assert_eq!(best_for("qwen_image_2_1_turbo"), ["objects"]);
    }
}
