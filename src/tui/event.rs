use std::{sync::mpsc, thread, time::Duration};

use anyhow::Result;
use crossterm::event::{self, KeyEvent, KeyEventKind, MouseEvent};

pub enum TuiEvent {
    Tick,
    Key(KeyEvent),
    Mouse(MouseEvent),
    Resize(u16, u16),
}

pub struct EventHandler {
    rx: mpsc::Receiver<TuiEvent>,
    pending: Option<TuiEvent>,
}

impl EventHandler {
    pub fn new(tick_rate: Duration) -> Self {
        Self::with_waker(tick_rate).0
    }

    pub(super) fn with_waker(tick_rate: Duration) -> (Self, mpsc::Sender<TuiEvent>) {
        let (tx, rx) = mpsc::channel();
        let event_tx = tx.clone();

        thread::spawn(move || {
            loop {
                if event::poll(tick_rate).unwrap_or(false) {
                    match event::read() {
                        Ok(event::Event::Key(key)) if should_forward_key_event(&key) => {
                            if event_tx.send(TuiEvent::Key(key)).is_err() {
                                break;
                            }
                        }
                        Ok(event::Event::Mouse(mouse)) => {
                            if event_tx.send(TuiEvent::Mouse(mouse)).is_err() {
                                break;
                            }
                        }
                        Ok(event::Event::Resize(width, height)) => {
                            if event_tx.send(TuiEvent::Resize(width, height)).is_err() {
                                break;
                            }
                        }
                        _ => {
                            if event_tx.send(TuiEvent::Tick).is_err() {
                                break;
                            }
                        }
                    }
                } else if event_tx.send(TuiEvent::Tick).is_err() {
                    break;
                }
            }
        });

        (Self { rx, pending: None }, tx)
    }

    pub fn recv(&mut self) -> Result<TuiEvent> {
        let event = match self.pending.take() {
            Some(event) => event,
            None => self.rx.recv()?,
        };

        if !matches!(event, TuiEvent::Tick) {
            return Ok(event);
        }

        // Ticks are notifications, not user input. Collapse a burst while
        // preserving the first keyboard, mouse, or resize event that follows.
        loop {
            match self.rx.try_recv() {
                Ok(TuiEvent::Tick) => {}
                Ok(event) => {
                    self.pending = Some(event);
                    break;
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            }
        }

        Ok(TuiEvent::Tick)
    }
}

fn should_forward_key_event(key: &KeyEvent) -> bool {
    matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    use super::{EventHandler, TuiEvent, should_forward_key_event};

    fn key(kind: KeyEventKind) -> KeyEvent {
        KeyEvent {
            code: KeyCode::Tab,
            modifiers: KeyModifiers::NONE,
            kind,
            state: KeyEventState::NONE,
        }
    }

    #[test]
    fn forwards_press_and_repeat_but_not_release() {
        assert!(should_forward_key_event(&key(KeyEventKind::Press)));
        assert!(should_forward_key_event(&key(KeyEventKind::Repeat)));
        assert!(!should_forward_key_event(&key(KeyEventKind::Release)));
    }

    #[test]
    fn coalesces_ticks_without_dropping_following_input() {
        let (tx, rx) = mpsc::channel();
        tx.send(TuiEvent::Tick).unwrap();
        tx.send(TuiEvent::Tick).unwrap();
        tx.send(TuiEvent::Tick).unwrap();
        tx.send(TuiEvent::Key(key(KeyEventKind::Press))).unwrap();
        tx.send(TuiEvent::Tick).unwrap();

        let mut handler = EventHandler { rx, pending: None };
        assert!(matches!(handler.recv().unwrap(), TuiEvent::Tick));
        assert!(matches!(handler.recv().unwrap(), TuiEvent::Key(_)));
        assert!(matches!(handler.recv().unwrap(), TuiEvent::Tick));
    }
}
