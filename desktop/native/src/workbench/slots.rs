//! One source of ordering. Hiding a command leaves its position unoccupied.
//! Adding a destination or preference never consumes a body's tab index.
use super::{Control, Page, caption::Caption};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Slot {
    Caption(Caption),
    Control(Control),
    Destination(Page),
    Progress,
    Sync,
    Export,
    Body,
}

impl Slot {
    pub(super) const COMMANDS: [Self; 6] = [
        Self::Sync,
        Self::Control(Control::Refresh),
        Self::Control(Control::Language),
        Self::Control(Control::Theme),
        Self::Control(Control::Filters),
        Self::Export,
    ];

    pub(super) fn order(self) -> isize {
        Caption::ALL
            .into_iter()
            .map(Self::Caption)
            .chain([Self::Control(Control::Rail)])
            .chain(Page::ALL.map(Self::Destination))
            .chain([Self::Progress])
            .chain(Self::COMMANDS)
            .chain([Self::Body])
            .position(|slot| slot == self)
            .expect("only registered shell slots can receive focus") as isize
            + 1
    }
}
