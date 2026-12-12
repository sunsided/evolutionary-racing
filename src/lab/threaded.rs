//! The worker for systems with threads.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use super::{Order, Report};
use crate::evolution::Evolution;

/// Handle to a thread that runs the evolution; dropping it ends the thread.
pub struct Worker {
    /// Orders to the thread.
    orders: Sender<Order>,
    /// Its reports.
    reports: Receiver<Report>,
}

impl Worker {
    /// Starts the thread, which then waits for orders.
    pub fn new(mut evolution: Evolution) -> Self {
        let (orders, inbox) = channel::<Order>();
        let (outbox, reports) = channel();
        thread::spawn(move || {
            for order in inbox {
                order.prepare(&mut evolution);
                let result = evolution.advance();
                if outbox.send(Report::new(&evolution, result)).is_err() {
                    return;
                }
            }
        });

        Self { orders, reports }
    }

    /// Passes on an order.
    ///
    /// # Panics
    ///
    /// Panics if the thread has panicked.
    pub fn order(&mut self, order: Order) {
        self.orders.send(order).expect("the lab worker has died");
    }

    /// The next finished generation, if there is one.
    pub fn report(&mut self) -> Option<Report> {
        self.reports.try_recv().ok()
    }
}
