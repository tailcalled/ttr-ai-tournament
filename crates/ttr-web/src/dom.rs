//! Tiny DOM construction helpers: a chainable element builder and a few
//! lookups. Panics on DOM API errors — a broken document is unrecoverable.

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Document, Element};

pub const SVG_NS: &str = "http://www.w3.org/2000/svg";

pub fn window() -> web_sys::Window {
    web_sys::window().expect("window")
}

pub fn document() -> Document {
    window().document().expect("document")
}

pub fn by_id(id: &str) -> Option<Element> {
    document().get_element_by_id(id)
}

/// Value of an `<input>` or `<select>` by id; empty string if missing.
pub fn value_of(id: &str) -> String {
    let Some(el) = by_id(id) else {
        return String::new();
    };
    element_value(&el)
}

pub fn element_value(el: &Element) -> String {
    if let Some(input) = el.dyn_ref::<web_sys::HtmlInputElement>() {
        input.value()
    } else if let Some(select) = el.dyn_ref::<web_sys::HtmlSelectElement>() {
        select.value()
    } else if let Some(area) = el.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        area.value()
    } else {
        String::new()
    }
}

/// Whether the checkbox with this id is checked; `false` if missing.
pub fn checked_of(id: &str) -> bool {
    by_id(id)
        .and_then(|el| el.dyn_into::<web_sys::HtmlInputElement>().ok())
        .is_some_and(|i| i.checked())
}

/// Chainable element builder.
pub struct El(pub Element);

impl El {
    pub fn new(tag: &str) -> El {
        El(document().create_element(tag).expect("create_element"))
    }

    pub fn svg(tag: &str) -> El {
        El(document()
            .create_element_ns(Some(SVG_NS), tag)
            .expect("create_element_ns"))
    }

    pub fn class(self, c: &str) -> El {
        self.attr("class", c)
    }

    pub fn attr(self, k: &str, v: &str) -> El {
        self.0.set_attribute(k, v).expect("set_attribute");
        self
    }

    pub fn attr_if(self, cond: bool, k: &str, v: &str) -> El {
        if cond { self.attr(k, v) } else { self }
    }

    pub fn text(self, t: &str) -> El {
        let node = document().create_text_node(t);
        self.0.append_child(&node).expect("append text");
        self
    }

    pub fn child(self, c: El) -> El {
        self.0.append_child(&c.0).expect("append child");
        self
    }

    pub fn child_if(self, cond: bool, c: impl FnOnce() -> El) -> El {
        if cond { self.child(c()) } else { self }
    }

}

/// Replace the contents of the `#app` root with `content`.
pub fn mount(content: El) {
    let root = by_id("app").expect("#app root exists");
    root.set_inner_html("");
    root.append_child(&content.0).expect("mount");
}

/// Transient error/info popup; removes itself after a few seconds.
pub fn toast(message: &str) {
    let host = match by_id("toasts") {
        Some(h) => h,
        None => {
            let h = El::new("div").attr("id", "toasts").0;
            document().body().expect("body").append_child(&h).expect("toasts host");
            h
        }
    };
    let t = El::new("div").class("toast").text(message).0;
    host.append_child(&t).expect("toast");
    let remove = Closure::once_into_js(move || t.remove());
    window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            remove.as_ref().unchecked_ref(),
            4000,
        )
        .expect("toast timeout");
}
