import { execFileSync } from "node:child_process";
import { build } from "./build.mjs";
execFileSync(build(),[],{stdio:"inherit"});
