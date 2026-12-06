let theme: "light" | "dark" = "light";

export function onToggle() {
  const next = flip(theme);
  theme = next;
}

function flip(current: "light" | "dark") {
  return current === "light" ? "dark" : "light";
}
