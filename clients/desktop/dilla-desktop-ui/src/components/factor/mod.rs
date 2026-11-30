//! Task 26's components (`components/factor/`): the six code boxes and the backup-code list
//! (packages/ui `CodeBoxes`, `CodeList`). They draw only; the screens own the state.

pub mod code_boxes;
pub mod code_list;

pub use code_boxes::{CODE_LENGTH, COMPLETE_DELAY, CodeBoxes, code_digits};
pub use code_list::{CodeList, columns as code_list_columns, copy_text, group_code};
