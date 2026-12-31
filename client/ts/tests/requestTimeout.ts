import { strict as assert } from 'node:assert';
import type { Request, Response } from 'express';
import { createRequestTimeout } from '../../../scripts/stats_utils/requestTimeout';

function makeResponse(): Response & { statusCode: number; body: unknown } {
  const res = {
    statusCode: 0,
    body: undefined as unknown,
    headersSent: false,
    // Fire the timeout callback immediately so the test exercises it.
    setTimeout: (_ms: number, onTimeout: () => void) => {
      onTimeout();
      return res;
    },
    status: (code: number) => {
      res.statusCode = code;
      return res;
    },
    send: (body: unknown) => {
      res.body = body;
      return res;
    },
  };
  return res as unknown as Response & { statusCode: number; body: unknown };
}

describe('request timeout middleware', () => {
  it('survives a query that shadows toString and still responds 503', () => {
    // Express parses ?toString=x into an own string property, which made the
    // old `${req.query}` log line throw inside the timer callback and took
    // the whole process down via the uncaughtException handler.
    const query = Object.assign(Object.create(Object.prototype), {
      toString: 'x',
      limit: '999999',
    });
    assert.throws(() => `${query}`, TypeError);

    const req = { method: 'GET', path: '/completeFills', query } as Request;
    const res = makeResponse();
    let continued = false;
    createRequestTimeout(30_000)(req, res, () => {
      continued = true;
    });

    assert.equal(continued, true);
    assert.equal(res.statusCode, 503);
    assert.deepEqual(res.body, { error: 'Request timeout' });
  });

  it('does not overwrite a response that already started', () => {
    const req = { method: 'GET', path: '/tickers', query: {} } as Request;
    const res = makeResponse();
    res.headersSent = true;
    createRequestTimeout(30_000)(req, res, () => {});

    assert.equal(res.statusCode, 0);
    assert.equal(res.body, undefined);
  });
});
