// Rule 15: a package's "sideEffects": false lets a module nothing uses go
// even when its statements are not syntactically pure. The honest package
// loses nothing observable; the lying one's unused module had a log, which
// disappears: the divergence the contract allows when the statement is
// false. A module that is used keeps its effects whatever the package says.
import { used } from "honest";
import { alsoUsed } from "lying";
console.log(used, alsoUsed);
