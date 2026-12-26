/** Symbol kinds of LSP, by what they are called here. */
export const KIND = {
  module: 2, class: 5, method: 6, property: 7, field: 8, constructor: 9, enum: 10, interface: 11, function: 12,
  variable: 13, constant: 14, enumMember: 22, struct: 23, type: 26,
  // (LSP has none: shown as a variable, and only its function knows it)
  parameter: 1013,
};
