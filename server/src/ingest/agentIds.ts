let next = 1;

/** Agent ids are process-wide: the transcript feed and the mod's reports share one sequence. */
export function nextAgentId(): number {
  return next++;
}
