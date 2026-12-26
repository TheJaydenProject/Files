/** `look.scale` as the settings have it now; the app sets it as settings arrive. */
let scale = 1;

export function setWindowScale(value: number): void {
  scale = value;
}

export function windowScale(): number {
  return scale;
}
