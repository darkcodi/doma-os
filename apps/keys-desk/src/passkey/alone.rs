use super::{Passkey, WINDOW};
use doma_ask::guard::Wait;
use doma_keys::firefox::Offer;
use doma_toolkit::*;

pub const APP: AppInfo = AppInfo {
    id: "keys",
    name: "Doma Keys",
};

pub struct Looked(Wait);

pub struct Alone {
    window: Passkey,
    tell: Box<dyn FnMut(Option<usize>)>,
    is_over: bool,
}

impl Alone {
    pub fn new(
        offer: Offer,
        cx: &mut Cx<Looked>,
        tell: impl FnMut(Option<usize>) + 'static,
    ) -> Alone {
        Alone {
            window: Passkey::new(offer, cx, Looked),
            tell: Box::new(tell),
            is_over: false,
        }
    }
}

impl App for Alone {
    type Msg = Looked;

    fn windows(&self) -> Vec<WindowSpec> {
        if self.is_over {
            Vec::new()
        } else {
            vec![self.window.window()]
        }
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        assert_eq!(window, WINDOW);
        self.window.view(cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Looked>) {
        if let Some(answer) = self.window.event(&event, cx, Looked)
            && !self.is_over
        {
            self.is_over = true;
            (self.tell)(answer);
        }
    }

    fn message(&mut self, Looked(wait): Looked, cx: &mut Cx<Looked>) {
        self.window.looked(wait, cx, Looked);
    }
}
