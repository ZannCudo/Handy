import React from "react";
import ReactDOM from "react-dom/client";
import "@/i18n";
import LiveCaptions from "./LiveCaptions";
import "./captions.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <LiveCaptions />
  </React.StrictMode>,
);
