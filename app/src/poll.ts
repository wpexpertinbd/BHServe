/** Ask the engine for the status now? Nobody looks at a hidden page; but until the first answer is there it goes on asking,
 *  or a first question that failed at login would leave the servers stopped ("start services on launch" waits for it). */
export const askNow = (now: { hidden: boolean; busy: boolean; asking: boolean; answered: boolean }): boolean =>
  !now.busy && !now.asking && (!now.hidden || !now.answered);
