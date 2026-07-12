import { Chronicle } from "./chronicle";
import { Game } from "./game";

const app = document.getElementById("app")!;
if (new URLSearchParams(location.search).get("replay") === "1") {
  // chronicle mode: don't join the game — scrub the durable fact log
  for (const id of ["crosshair", "lockhint", "garage"]) {
    const el = document.getElementById(id);
    if (el) el.style.display = "none";
  }
  document.body.classList.add("chronicle");
  new Chronicle(app);
} else {
  new Game(app);
}
