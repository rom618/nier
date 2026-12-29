export function isMac(): boolean {
  return navigator.platform.startsWith("Mac");
}

/** The names of the keys as the person reads them: a Mac has Cmd and Option. Ctrl C stays, as in a terminal. */
export function keyLabel(text: string, mac: boolean): string {
  return mac ? text.replace(/\bCtrl\b(?! C\b)/g, "Cmd").replace(/\bAlt\b/g, "Option") : text;
}

/** The keys that show the slot numbers while held after a moment. */
export function holdsSlotNumbers(key: string, mac: boolean): boolean {
  return key === "Control" || (mac && key === "Meta");
}
