/**
 * @finops/web — Prettier config.
 *
 * Re-exports the shared baseline from @finops/config so formatting options are
 * not redefined locally (Requirements 2.6, 10.5).
 */
module.exports = require("@finops/config/prettier-preset");
