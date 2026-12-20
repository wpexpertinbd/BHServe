import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { StoreProvider } from "./store";
import { UpdaterProvider } from "./updater";
import "./styles.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <StoreProvider>
      <UpdaterProvider>
        <App />
      </UpdaterProvider>
    </StoreProvider>
  </StrictMode>,
);
