import { render } from "preact";
import { App } from "./App.jsx";
import "./styles.css";

const root = document.getElementById("app");
if (root) {
  const config = {
    most: Number(root.dataset.most) || 50,
    backUrl: root.dataset.backUrl || null,
    origin: root.dataset.origin || location.origin,
  };
  render(<App config={config} />, root);
}
