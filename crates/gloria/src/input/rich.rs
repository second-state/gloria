//! The editing of an editing host by the user (`contenteditable`, `designMode`).

use crate::page::Page;

impl Page {
    /// True if the selection of the document is in an editing host that has the focus.
    pub(crate) fn can_edit_selection(&self) -> bool {
        false
    }

    /// Removes the selected content of the editing host. `input_type` is the type of the input events.
    pub(crate) fn delete_selection_by(&mut self, _input_type: &'static str) -> bool {
        false
    }

    /// Puts the data of the clipboard into the editing host with the focus.
    pub(crate) fn paste_into_host(&mut self, _text: Option<String>, _html: Option<String>) -> bool {
        false
    }
}
