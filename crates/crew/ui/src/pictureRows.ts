/** A picture group on screen, and how to reply to one of its pictures. */
export const pictureRows = new WeakMap<Element, (path: string) => void>();

/** What a picture group on screen is written as, to find one of its pictures. */
export const pictureWords = new WeakMap<Element, string>();
