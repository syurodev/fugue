import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../kit/tokens.css";
import { App } from "./App";
import { KitShowcase } from "./KitShowcase";
import { connectToHost } from "./rpc/connection";

const root = document.getElementById("root");
if (!root) throw new Error("the page has no #root element");

const isShowcase = new URLSearchParams(window.location.search).has("showcase");

createRoot(root).render(<StrictMode>{isShowcase ? <KitShowcase /> : <App connection={connectToHost()} />}</StrictMode>);
