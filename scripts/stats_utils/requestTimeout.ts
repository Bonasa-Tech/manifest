import type { RequestHandler } from 'express';

/**
 * Respond 503 when a response makes no progress for timeoutMs.
 *
 * The timer callback must never throw: it runs outside any route's try/catch,
 * so a throw here reaches the uncaughtException handler, which exits the
 * process. The previous inline version interpolated `${req.query}` into the
 * log line, and a request carrying ?toString=... shadows the query object's
 * toString with a string, making that coercion throw — one unread slow
 * download then ended the server (GHSA-gvvq-vx6g-c5mv). Pass req.query as its
 * own console argument so it is inspected, never coerced to a string.
 */
export function createRequestTimeout(timeoutMs: number): RequestHandler {
  return (req, res, next) => {
    res.setTimeout(timeoutMs, () => {
      console.error('Request timeout:', req.method, req.path, req.query);
      if (!res.headersSent) {
        res.status(503).send({ error: 'Request timeout' });
      }
    });
    next();
  };
}
