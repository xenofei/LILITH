// A fixture file whose bare sites an allow-list row counts (background_warnings.rs,
// the_allow_list_lets_counted_sites_through).

fn counted() {
    tracing::warn!("a background failure"); // bare
    tracing::error!("another"); // bare
}
