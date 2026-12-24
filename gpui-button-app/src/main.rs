use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;

struct HelloApp;

impl Render for HelloApp {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Button::new("my-button")
                    .primary()
                    .label("Click me")
                    .on_click(|_, _, _| println!("Button clicked!")),
            )
    }
}

fn main() {
    gpui_kit::application().run(move |cx| {
        // Set up gpui-kit before using its components.
        gpui_kit::init(cx);

        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| HelloApp))
            .detach_and_log_err(cx);
    });
}
