import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";
import { applyLook, loadLook } from "./lib/theme";

// Colours, dark mode and help texts are per device: set before the first paint.
applyLook(loadLook());
mount(App, { target: document.getElementById("app")! });
