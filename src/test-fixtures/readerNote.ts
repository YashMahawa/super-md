type Payload = Parameters<NonNullable<Window["supermdLoad"]>>[0];
type Defaults = "mode" | "dark" | "fullscreen" | "font" | "size" | "colors" | "zoom";

export function loadReaderNote(note: Omit<Payload, Defaults> & Partial<Pick<Payload, Defaults>>): void {
  window.supermdLoad!({
    mode: "reader",
    dark: false,
    fullscreen: false,
    font: "sans",
    size: 16,
    colors: { primary: "#386a57" },
    zoom: 100,
    ...note,
  });
}
