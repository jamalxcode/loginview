//! The Mac app: a native AppKit window, menus and menu bar item on top of `lccore`.
mod notice;
mod ui;
mod view;

fn main() {
    ui::run();
}
