//! The resources that come with LILITH ([`super::ResourceScope::Shipped`]; PFP-R9): resource
//! files compiled into the core, which nothing changes or deletes.

use std::sync::LazyLock;

use super::Resource;

/// The files, each a whole resource file.
const FILES: [&str; 1] = [include_str!("../../profiles/anima.json")];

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
            assert!(read.best_for.is_empty(), "only a comparison fills it");
        }
        let anima = of_kind("model_profile").find(|r| r.id == "anima").unwrap();
        let anima = ModelProfile::parse(&anima.data).unwrap();
        assert_eq!(anima.licence.flags, ["non_commercial"]);
    }
}
