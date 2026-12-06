import * as api from "./api.js";
import { createApp } from "./app.js";

const app = createApp(document.getElementById("root"), api, { pollMs: 5000 });
app.refresh();
api.onChanged(() => app.refresh()).catch(() => {});
