/** Something to tell whoever asked. Every other error only says that it failed. */
export class Problem extends Error {
  constructor(message, status = 422) {
    super(message);
    this.status = status;
  }
}

export function must(condition, message, status) {
  if (!condition) throw new Problem(message, status);
}
