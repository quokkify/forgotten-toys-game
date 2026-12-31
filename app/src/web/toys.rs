//! `window.__toys`, through which the browser tests see the game. They can only look.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Object, Reflect};
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

/// What `window.__toys.state()` returns: `null` until there has been a frame.
pub struct Toys(Rc<RefCell<JsValue>>);

impl Toys {
    pub fn hang() -> Self {
        let state = Rc::new(RefCell::new(JsValue::NULL));
        let last = state.clone();
        let tell = Closure::<dyn Fn() -> JsValue>::new(move || last.borrow().clone());
        let toys = Object::new();
        let hung = Reflect::set(&toys, &"state".into(), tell.as_ref())
            .and_then(|_| Reflect::set(&js_sys::global(), &"__toys".into(), &toys));
        if let Err(error) = hung {
            log::error!("the tests will not see the game: {error:?}");
        }
        // The page needs it for as long as it lives.
        tell.forget();
        Self(state)
    }

    pub fn show(&self, state: String) {
        *self.0.borrow_mut() = state.into();
    }
}
