//! A registration belongs to one supervised launch on a live queue.
//! Packet handlers keep the original network across an asynchronous answer.
use super::Network;
use std::{cell::RefCell, collections::HashSet, io, rc::Rc};

type App = (u32, Rc<Network>);

pub struct Routes {
    apps: RefCell<Rc<[App]>>,
    issued: RefCell<HashSet<u32>>,
}

/// Dropping the registration stops pending decisions too. The trusted
/// launcher separately destroys the group's sockets and ends the group.
#[must_use]
pub struct Registration<'a> {
    routes: &'a Routes,
    mark: u32,
}

impl Routes {
    pub(super) fn new() -> Self {
        Self {
            apps: RefCell::default(),
            issued: RefCell::default(),
        }
    }

    /// The launcher attached this mark to the still-empty protected group.
    /// Neither a duplicate group nor a retired mark can be readmitted.
    pub fn register(&self, mark: u32, app: Rc<Network>) -> io::Result<Registration<'_>> {
        let mut apps = self.apps.borrow_mut();
        if mark == 0
            || app.revoked.get()
            || apps.iter().any(|(_, old)| old.group == app.group)
            || !self.issued.borrow_mut().insert(mark)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut next = apps.to_vec();
        next.push((mark, app));
        *apps = next.into();
        Ok(Registration { routes: self, mark })
    }

    pub(super) fn snapshot(&self) -> Rc<[App]> {
        self.apps.borrow().clone()
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut apps = self.routes.apps.borrow_mut();
        let mut next = apps.to_vec();
        let slot = next.iter().position(|(m, _)| *m == self.mark).unwrap();
        let (_, departing) = next.swap_remove(slot);
        departing.stop();
        // A later occupant of a cgroup number cannot inherit a return path.
        for (_, other) in &next {
            other
                .callback
                .borrow_mut()
                .take_if(|cb| cb.target_group == departing.group);
        }
        *apps = next.into();
    }
}

impl Drop for Routes {
    fn drop(&mut self) {
        for (_, app) in self.apps.get_mut().iter() {
            app.stop();
        }
    }
}
