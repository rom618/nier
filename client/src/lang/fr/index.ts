import common from "./common.json";
import conversation from "./conversation.json";
import figures from "./figures.json";
import screens from "./screens.json";
import server from "./server.json";
import settings from "./settings.json";
import { typeset } from "./typography";

export default typeset({ ...common, ...conversation, ...figures, ...screens, ...server, ...settings });
