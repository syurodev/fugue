import { mysql } from "./mysql";
import { postgres } from "./postgres";
import { createEngineRegistry } from "./types";

/** The engines the app ships. MariaDB uses the MySQL engine on the wire. */
export const ENGINES = createEngineRegistry([postgres, mysql]);
