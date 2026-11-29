import { beforeAll, describe, expect, it } from 'vitest';
import { get, post, put } from '../lib/api.ts';
import { createActiveDog, registerAdmin, registerUser, type TestUser } from '../lib/fixtures.ts';
import {
  CONVERSATION_DOG_KEYS, CONVERSATION_KEYS, expectBareError, expectError, expectIsoDate, expectKeys,
  expectValidationError, MESSAGE_KEYS, PARTICIPANT_KEYS, UNAUTHORIZED,
} from '../lib/shapes.ts';

let admin: TestUser;

beforeAll(async () => {
  admin = await registerAdmin();
});

async function pair() {
  const [alice, bob] = await Promise.all([registerUser({ firstName: 'Alice' }), registerUser({ firstName: 'Bob' })]);
  return { alice, bob };
}

async function startConversation(from: TestUser, to: TestUser, extra: Record<string, unknown> = {}) {
  const res = await post('/api/messages/conversations', { participantId: to.id, ...extra }, { token: from.token });
  expect(res.status, res.text).toBe(200);
  return res.body.conversation;
}

async function send(from: TestUser, to: TestUser, conversationId: string, content: string) {
  const res = await post(`/api/messages/conversations/${conversationId}/messages`, { content, receiverId: to.id }, { token: from.token });
  expect(res.status, res.text).toBe(200);
  return res.body.message;
}

function expectConversationShape(c: any) {
  expectKeys(c, CONVERSATION_KEYS, 'conversation');
  expect(c.participants).toHaveLength(2);
  for (const p of c.participants) expectKeys(p, PARTICIPANT_KEYS, 'participant');
  if (c.dog !== null) expectKeys(c.dog, CONVERSATION_DOG_KEYS, 'conversation.dog');
  expectIsoDate(c.lastMessageAt);
}

function expectMessageShape(m: any) {
  expectKeys(m, MESSAGE_KEYS, 'message');
  expectKeys(m.sender, PARTICIPANT_KEYS, 'message.sender');
  expectKeys(m.receiver, PARTICIPANT_KEYS, 'message.receiver');
  expectIsoDate(m.createdAt);
}

describe('POST /api/messages/conversations', () => {
  it('creates a conversation between the caller and a participant', async () => {
    const { alice, bob } = await pair();
    const res = await post('/api/messages/conversations', { participantId: bob.id }, { token: alice.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'conversation']);
    const c = res.body.conversation;
    expectConversationShape(c);
    expect(c).toMatchObject({ dogId: null, dog: null, lastMessage: null });
    expect(c.participants.map((p: any) => p.id).sort()).toEqual([alice.id, bob.id].sort());
  });

  it('links a dog and sends an initial message', async () => {
    const { alice, bob } = await pair();
    const dog = await createActiveDog(bob.token, admin.token);
    const c = await startConversation(alice, bob, { dogId: dog.id, initialMessage: 'Is he available?' });
    expectConversationShape(c);
    expect(c).toMatchObject({ dogId: dog.id, lastMessage: 'Is he available?' });
    expect(c.dog).toEqual({ id: dog.id, name: dog.name, breed: dog.breed, mainImage: null });

    const msgs = (await get(`/api/messages/conversations/${c.id}/messages`, { token: bob.token })).body.messages;
    expect(msgs).toHaveLength(1);
    expect(msgs[0]).toMatchObject({ content: 'Is he available?', senderId: alice.id, receiverId: bob.id, read: false });
  });

  it('returns the existing conversation instead of duplicating it', async () => {
    const { alice, bob } = await pair();
    const first = await startConversation(alice, bob);
    const again = await startConversation(alice, bob);
    const reversed = await startConversation(bob, alice);
    expect(again.id).toBe(first.id);
    expect(reversed.id).toBe(first.id);
    expectConversationShape(again);
  });

  it('keeps separate conversations per dog', async () => {
    const { alice, bob } = await pair();
    const dog1 = await createActiveDog(bob.token, admin.token);
    const dog2 = await createActiveDog(bob.token, admin.token);
    const c1 = await startConversation(alice, bob, { dogId: dog1.id });
    const c2 = await startConversation(alice, bob, { dogId: dog2.id });
    expect(c2.id).not.toBe(c1.id);
    expect((await startConversation(alice, bob, { dogId: dog1.id })).id).toBe(c1.id);
  });

  it('validates the participant', async () => {
    const { alice } = await pair();
    expectBareError(await post('/api/messages/conversations', {}, { token: alice.token }), 400, 'Participant ID is required');
    expectBareError(
      await post('/api/messages/conversations', { participantId: alice.id }, { token: alice.token }),
      400,
      'Cannot create conversation with yourself',
    );
    expectBareError(
      await post('/api/messages/conversations', { participantId: 'cdoesnotexist0000000000000' }, { token: alice.token }),
      400,
      'Participant not found',
    );
  });
});

describe('GET /api/messages/conversations', () => {
  it("lists the caller's conversations, most recent activity first", async () => {
    const { alice, bob } = await pair();
    const carol = await registerUser({ firstName: 'Carol' });
    const withBob = await startConversation(alice, bob);
    const withCarol = await startConversation(alice, carol);
    await send(bob, alice, withBob.id, 'bump');

    const res = await get('/api/messages/conversations', { token: alice.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'conversations', 'total']);
    expect(res.body.total).toBe(2);
    expect(res.body.conversations.map((c: any) => c.id)).toEqual([withBob.id, withCarol.id]);
    expect(res.body.conversations[0].lastMessage).toBe('bump');
    res.body.conversations.forEach(expectConversationShape);

    expect((await get('/api/messages/conversations', { token: carol.token })).body.conversations.map((c: any) => c.id))
      .toEqual([withCarol.id]);
  });

  it('is empty for a new user', async () => {
    const u = await registerUser();
    expect((await get('/api/messages/conversations', { token: u.token })).body)
      .toEqual({ success: true, conversations: [], total: 0 });
  });
});

describe('POST /api/messages/conversations/:id/messages', () => {
  it('sends a trimmed message and updates the conversation preview', async () => {
    const { alice, bob } = await pair();
    const c = await startConversation(alice, bob);

    const res = await post(
      `/api/messages/conversations/${c.id}/messages`,
      { content: '  Hello Bob!  ', receiverId: bob.id },
      { token: alice.token },
    );
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'message']);
    expectMessageShape(res.body.message);
    expect(res.body.message).toMatchObject({
      content: 'Hello Bob!',
      read: false,
      conversationId: c.id,
      senderId: alice.id,
      receiverId: bob.id,
      sender: { id: alice.id, firstName: 'Alice' },
      receiver: { id: bob.id, firstName: 'Bob' },
    });

    const convo = (await get('/api/messages/conversations', { token: bob.token })).body.conversations[0];
    expect(convo.lastMessage).toBe('Hello Bob!');
    expect(new Date(convo.lastMessageAt).getTime()).toBeGreaterThanOrEqual(new Date(c.lastMessageAt).getTime());
  });

  it('accepts exactly 2000 characters', async () => {
    const { alice, bob } = await pair();
    const c = await startConversation(alice, bob);
    expect((await send(alice, bob, c.id, 'x'.repeat(2000))).content).toHaveLength(2000);
  });

  it.each([
    [{ content: '   ', receiverId: 'x' }, 'Message must be between 1 and 2000 characters'],
    [{ content: 'x'.repeat(2001), receiverId: 'x' }, 'Message must be between 1 and 2000 characters'],
    [{ content: 'hi' }, 'Receiver ID is required'],
  ])('validates %#', async (body, message) => {
    const { alice, bob } = await pair();
    const c = await startConversation(alice, bob);
    expectValidationError(await post(`/api/messages/conversations/${c.id}/messages`, body, { token: alice.token }), message);
  });

  it('only allows the other participant as receiver', async () => {
    const { alice, bob } = await pair();
    const outsider = await registerUser();
    const c = await startConversation(alice, bob);
    for (const receiverId of [alice.id, outsider.id]) {
      expectBareError(
        await post(`/api/messages/conversations/${c.id}/messages`, { content: 'hi', receiverId }, { token: alice.token }),
        400,
        'Invalid receiver for this conversation',
      );
    }
  });

  it('404s for non-participants and unknown conversations', async () => {
    const { alice, bob } = await pair();
    const outsider = await registerUser();
    const c = await startConversation(alice, bob);
    expectBareError(
      await post(`/api/messages/conversations/${c.id}/messages`, { content: 'hi', receiverId: bob.id }, { token: outsider.token }),
      404,
      'Conversation not found',
    );
    expectBareError(
      await post('/api/messages/conversations/cdoesnotexist0000000000000/messages', { content: 'hi', receiverId: bob.id }, { token: alice.token }),
      404,
      'Conversation not found',
    );
  });
});

describe('GET /api/messages/conversations/:id/messages', () => {
  it('returns messages oldest first', async () => {
    const { alice, bob } = await pair();
    const c = await startConversation(alice, bob);
    const m1 = await send(alice, bob, c.id, 'one');
    const m2 = await send(bob, alice, c.id, 'two');
    const m3 = await send(alice, bob, c.id, 'three');

    const res = await get(`/api/messages/conversations/${c.id}/messages`, { token: bob.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'messages', 'total']);
    expect(res.body.total).toBe(3);
    expect(res.body.messages.map((m: any) => m.id)).toEqual([m1.id, m2.id, m3.id]);
    res.body.messages.forEach(expectMessageShape);
    expect(res.body.messages[1]).toEqual(m2);
  });

  it('404s for non-participants', async () => {
    const { alice, bob } = await pair();
    const outsider = await registerUser();
    const c = await startConversation(alice, bob);
    expectBareError(await get(`/api/messages/conversations/${c.id}/messages`, { token: outsider.token }), 404, 'Conversation not found');
  });
});

describe('unread counts and read receipts', () => {
  it('counts unread messages addressed to the caller across conversations', async () => {
    const { alice, bob } = await pair();
    const carol = await registerUser();
    const c1 = await startConversation(bob, alice);
    const c2 = await startConversation(carol, alice);
    await send(bob, alice, c1.id, 'a');
    await send(bob, alice, c1.id, 'b');
    await send(carol, alice, c2.id, 'c');
    await send(alice, bob, c1.id, 'reply');

    const res = await get('/api/messages/unread-count', { token: alice.token });
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ success: true, count: 3 });
    expect((await get('/api/messages/unread-count', { token: bob.token })).body.count).toBe(1);
  });

  it("marks only the caller's received messages in one conversation as read", async () => {
    const { alice, bob } = await pair();
    const carol = await registerUser();
    const c1 = await startConversation(bob, alice);
    const c2 = await startConversation(carol, alice);
    await send(bob, alice, c1.id, 'to alice');
    await send(alice, bob, c1.id, 'to bob');
    await send(carol, alice, c2.id, 'from carol');

    const res = await put(`/api/messages/conversations/${c1.id}/read`, undefined, { token: alice.token });
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ success: true });

    expect((await get('/api/messages/unread-count', { token: alice.token })).body.count).toBe(1);
    expect((await get('/api/messages/unread-count', { token: bob.token })).body.count).toBe(1);

    const msgs = (await get(`/api/messages/conversations/${c1.id}/messages`, { token: alice.token })).body.messages;
    expect(msgs.map((m: any) => [m.content, m.read])).toEqual([['to alice', true], ['to bob', false]]);
  });

  it('404s when marking a conversation the caller is not in', async () => {
    const { alice, bob } = await pair();
    const outsider = await registerUser();
    const c = await startConversation(alice, bob);
    expectBareError(await put(`/api/messages/conversations/${c.id}/read`, undefined, { token: outsider.token }), 404, 'Conversation not found');
  });
});

describe('messaging requires authentication', () => {
  it.each([
    ['GET', '/api/messages/unread-count'],
    ['GET', '/api/messages/conversations'],
    ['POST', '/api/messages/conversations'],
    ['GET', '/api/messages/conversations/x/messages'],
    ['POST', '/api/messages/conversations/x/messages'],
    ['PUT', '/api/messages/conversations/x/read'],
  ])('%s %s', async (method, path) => {
    const res = method === 'GET' ? await get(path) : method === 'POST' ? await post(path, {}) : await put(path, {});
    expectError(res, 401, UNAUTHORIZED);
  });
});
