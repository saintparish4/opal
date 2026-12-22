// Rule 15: every module here is in a package that says "sideEffects": false,
// and every one is used, so nothing it does to its exports may be left out.
import Default, { viaFunction, viaClass, viaConst, viaCall, assigned, Late } from "setup";
import { importedThenExported } from "setup/imported-then-exported";
import { exportedFrom } from "setup/exported-from";
import { starred } from "setup/starred";
import { twice } from "setup/twice";
import * as namespace from "setup/namespace";
import { reader } from "setup/reader";
console.log(viaFunction.a, viaClass.b, viaConst.c, viaCall.get("d"), assigned, Late.f(), Default.g);
console.log(importedThenExported, exportedFrom, starred, twice);
console.log(namespace.inner.set, Object.keys(namespace));
console.log(reader());
