const ICON: &[u8] = include_bytes!("../../../packaging/rsrdp-client.png");

fn main() {
    rune::prewarm_gpu();
    // The image is built in, and a window without it is no reason not to start.
    let _ = rune::set_app_icon(ICON);
    // Runs with arguments are snapshots and fixtures, which need the same size every time.
    let window = (std::env::args_os().len() == 1).then(rsrdp_app::saved_window).flatten();
    rsrdp_app::app_at(window).run();
}
