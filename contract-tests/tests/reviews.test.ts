import { beforeAll, describe, expect, it } from 'vitest';
import { get, post } from '../lib/api.ts';
import { createActiveDog, registerAdmin, registerUser, type TestUser } from '../lib/fixtures.ts';
import {
  expectBareError, expectError, expectIsoDate, expectKeys, expectValidationError, REVIEW_KEYS,
  REVIEWER_KEYS, UNAUTHORIZED,
} from '../lib/shapes.ts';

let owner: TestUser;
let admin: TestUser;

beforeAll(async () => {
  [owner, admin] = await Promise.all([registerUser(), registerAdmin()]);
});

describe('POST /api/reviews', () => {
  it('creates a review', async () => {
    const reviewer = await registerUser({ firstName: 'Rita' });
    const dog = await createActiveDog(owner.token, admin.token);

    const res = await post('/api/reviews', { dogId: dog.id, rating: 4, comment: 'Great temperament' }, { token: reviewer.token });
    expect(res.status).toBe(201);
    expectKeys(res.body, ['success', 'review']);
    expectKeys(res.body.review, REVIEW_KEYS, 'review');
    expectKeys(res.body.review.reviewer, REVIEWER_KEYS, 'review.reviewer');
    expect(res.body.review).toMatchObject({
      rating: 4,
      comment: 'Great temperament',
      dogId: dog.id,
      reviewerId: reviewer.id,
      reviewer: { id: reviewer.id, firstName: 'Rita', lastName: 'User', avatar: null },
    });
    expectIsoDate(res.body.review.createdAt);
  });

  it('accepts the rating as a string', async () => {
    const reviewer = await registerUser();
    const dog = await createActiveDog(owner.token, admin.token);
    const res = await post('/api/reviews', { dogId: dog.id, rating: '5', comment: 'Superb dog' }, { token: reviewer.token });
    expect(res.status).toBe(201);
    expect(res.body.review.rating).toBe(5);
  });

  it('forbids reviewing your own dog', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    expectBareError(
      await post('/api/reviews', { dogId: dog.id, rating: 5, comment: 'My dog is great' }, { token: owner.token }),
      400,
      'You cannot review your own dog',
    );
  });

  it('allows one review per user per dog', async () => {
    const reviewer = await registerUser();
    const dog = await createActiveDog(owner.token, admin.token);
    await post('/api/reviews', { dogId: dog.id, rating: 5, comment: 'First review' }, { token: reviewer.token });
    expectBareError(
      await post('/api/reviews', { dogId: dog.id, rating: 1, comment: 'Second review' }, { token: reviewer.token }),
      400,
      'You have already reviewed this dog',
    );
  });

  it('404s for an unknown dog', async () => {
    const reviewer = await registerUser();
    expectBareError(
      await post('/api/reviews', { dogId: 'cdoesnotexist0000000000000', rating: 5, comment: 'Who is this' }, { token: reviewer.token }),
      404,
      'Dog not found',
    );
  });

  it.each([
    [{ rating: 5, comment: 'Valid comment' }, 'Dog ID is required'],
    [{ dogId: 'x', rating: 0, comment: 'Valid comment' }, 'Rating must be between 1 and 5'],
    [{ dogId: 'x', rating: 6, comment: 'Valid comment' }, 'Rating must be between 1 and 5'],
    [{ dogId: 'x', rating: 4.5, comment: 'Valid comment' }, 'Rating must be between 1 and 5'],
    [{ dogId: 'x', rating: 5, comment: '  abc  ' }, 'Comment must be at least 5 characters'],
  ])('validates %j', async (body, message) => {
    const reviewer = await registerUser();
    expectValidationError(await post('/api/reviews', body, { token: reviewer.token }), message);
  });

  it('requires authentication', async () => {
    expectError(await post('/api/reviews', { dogId: 'x', rating: 5, comment: 'Hello there' }), 401, UNAUTHORIZED);
  });
});

describe('GET /api/reviews/dog/:dogId', () => {
  it('lists reviews newest first with total and average rating (1 d.p.)', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    const ids: string[] = [];
    for (const rating of [5, 4, 4]) {
      const reviewer = await registerUser();
      const res = await post('/api/reviews', { dogId: dog.id, rating, comment: `Rated ${rating} stars` }, { token: reviewer.token });
      ids.push(res.body.review.id);
    }

    const res = await get(`/api/reviews/dog/${dog.id}`);
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'reviews', 'stats']);
    expect(res.body.stats).toEqual({ total: 3, avgRating: 4.3 });
    expect(res.body.reviews.map((r: any) => r.id)).toEqual([...ids].reverse());
    for (const r of res.body.reviews) {
      expectKeys(r, REVIEW_KEYS, 'review');
      expectKeys(r.reviewer, REVIEWER_KEYS, 'review.reviewer');
    }
  });

  it('shows reviews on the dog detail page too', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    const reviewer = await registerUser();
    await post('/api/reviews', { dogId: dog.id, rating: 3, comment: 'Decent enough' }, { token: reviewer.token });

    const detail = await get(`/api/dogs/${dog.id}`);
    expect(detail.body.dog.reviews).toHaveLength(1);
    expectKeys(detail.body.dog.reviews[0], REVIEW_KEYS, 'dog.reviews[0]');
    expectKeys(detail.body.dog.reviews[0].reviewer, REVIEWER_KEYS);
  });

  it('returns zeroed stats for a dog with no reviews, or an unknown dog', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    const empty = { success: true, reviews: [], stats: { total: 0, avgRating: 0 } };
    expect((await get(`/api/reviews/dog/${dog.id}`)).body).toEqual(empty);
    expect((await get('/api/reviews/dog/cdoesnotexist0000000000000')).body).toEqual(empty);
  });
});
