const BRP_WINDOW_FOCUSED: &str = "BRP_EXTRAS_WINDOW_FOCUSED";

pub(crate) fn requested_background_start() -> bool {
    std::env::var_os(BRP_WINDOW_FOCUSED).is_some_and(|value| value == "false")
}
