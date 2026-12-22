//! What goes with a question: the sizes the app, the agent and the engine agree on.

/// The most one picture may be, as the file it came from.
pub const IMAGE_MAX: u64 = 10 * 1024 * 1024;
/// The most the files of one question may hold together, as the files they came from.
pub const QUESTION_MAX: u64 = 4 * IMAGE_MAX;
/// What the engine takes as one request body unless it is started with another `--max-payload-mib`.
pub const ENGINE_BODY_MAX: usize = 256 << 20;
/// The most a send request may be: the files as base64 (4/3 of their size), and room for the text and the JSON.
pub const SEND_BODY_MAX: usize = QUESTION_MAX as usize / 3 * 4 + (8 << 20);
/// What the pictures of a whole chat may hold as base64, since every question sends the earlier ones again: the
/// engine's limit less room for the words.
pub const CHAT_PICTURES_MAX: usize = ENGINE_BODY_MAX - (16 << 20);

/// The most an attach request may be: one image as base64, and room for the JSON.
pub const ATTACH_BODY_MAX: usize = IMAGE_MAX as usize / 3 * 4 + (1 << 20);

/// The refusal of a request whose body is larger than its route takes.
pub fn too_much() -> &'static str {
    "That is too much to send at once. Attach fewer or smaller files."
}
