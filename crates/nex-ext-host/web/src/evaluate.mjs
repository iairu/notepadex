// The one place that makes functions of text: the code of extensions and of
// the npm packages they install, which nobody has before they are installed.
// It runs only in the sandbox (frame.js, see README.md): without the app's
// page, its storage, the user's files or the network.

/** A function with the parameters `names` that runs `code`. */
export const functionOf = (names, code) => new Function(...names, code);
