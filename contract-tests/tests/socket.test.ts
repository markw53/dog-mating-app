import { describe, expect, it } from 'vitest';
import { post } from '../lib/api.ts';
import { registerUser } from '../lib/fixtures.ts';
import { signToken } from '../lib/jwt.ts';
import { connect, connected, connectError, nextEvent, record } from '../lib/socket.ts';

// Socket.io is server-to-client only: clients authenticate with their JWT,
// join a room per user, and receive `newMessage` for messages sent to them
// via the REST API. The mobile app consumes this.

describe('socket authentication', () => {
  it('refuses connections without a token', async () => {
    const err = await connectError(connect(undefined));
    expect(err.message).toBe('Authentication required');
  });

  it('refuses invalid tokens', async () => {
    expect((await connectError(connect('garbage'))).message).toBe('Invalid token');
    const now = Math.floor(Date.now() / 1000);
    const expired = signToken({ id: 'someone', iat: now - 7200, exp: now - 3600 });
    expect((await connectError(connect(expired))).message).toBe('Invalid token');
  });

  it('accepts a valid token over websocket and over long-polling', async () => {
    const u = await registerUser();
    await connected(connect(u.token, ['websocket']));
    await connected(connect(u.token, ['polling']));
    await connected(connect(u.token, ['polling', 'websocket']));
  });
});

describe('newMessage events', () => {
  it('delivers a sent message to every socket of the receiver, not the sender', async () => {
    const [alice, bob] = await Promise.all([registerUser({ firstName: 'Alice' }), registerUser({ firstName: 'Bob' })]);
    const bobPhone = connect(bob.token);
    const bobTablet = connect(bob.token, ['polling']);
    const aliceSocket = connect(alice.token);
    await Promise.all([connected(bobPhone), connected(bobTablet), connected(aliceSocket)]);
    const aliceSaw = record(aliceSocket, 'newMessage');

    const convo = (await post('/api/messages/conversations', { participantId: bob.id }, { token: alice.token })).body.conversation;

    const onPhone = nextEvent(bobPhone, 'newMessage');
    const onTablet = nextEvent(bobTablet, 'newMessage');
    const sent = await post(
      `/api/messages/conversations/${convo.id}/messages`,
      { content: 'Hi Bob', receiverId: bob.id },
      { token: alice.token },
    );

    // The event payload is exactly the REST response's `message`
    expect(await onPhone).toEqual(sent.body.message);
    expect(await onTablet).toEqual(sent.body.message);

    await new Promise((r) => setTimeout(r, 200));
    expect(aliceSaw).toEqual([]);
  });

  it("emits the conversation's initial message too", async () => {
    const [alice, bob] = await Promise.all([registerUser(), registerUser()]);
    const bobSocket = connect(bob.token);
    await connected(bobSocket);

    const event = nextEvent(bobSocket, 'newMessage');
    const res = await post(
      '/api/messages/conversations',
      { participantId: bob.id, initialMessage: 'Hello from a new conversation' },
      { token: alice.token },
    );
    const msg = await event;
    expect(msg).toMatchObject({
      content: 'Hello from a new conversation',
      conversationId: res.body.conversation.id,
      senderId: alice.id,
      receiverId: bob.id,
    });
  });

  it('does not leak messages to other users', async () => {
    const [alice, bob, eve] = await Promise.all([registerUser(), registerUser(), registerUser()]);
    const eveSocket = connect(eve.token);
    const bobSocket = connect(bob.token);
    await Promise.all([connected(eveSocket), connected(bobSocket)]);
    const eveSaw = record(eveSocket, 'newMessage');

    const convo = (await post('/api/messages/conversations', { participantId: bob.id }, { token: alice.token })).body.conversation;
    const bobGot = nextEvent(bobSocket, 'newMessage');
    await post(`/api/messages/conversations/${convo.id}/messages`, { content: 'secret', receiverId: bob.id }, { token: alice.token });
    await bobGot;

    await new Promise((r) => setTimeout(r, 200));
    expect(eveSaw).toEqual([]);
  });

  it('ignores events emitted by clients', async () => {
    const [alice, bob] = await Promise.all([registerUser(), registerUser()]);
    const aliceSocket = connect(alice.token);
    const bobSocket = connect(bob.token);
    await Promise.all([connected(aliceSocket), connected(bobSocket)]);
    const bobSaw = record(bobSocket, 'newMessage');

    aliceSocket.emit('newMessage', { content: 'spoofed', receiverId: bob.id });
    aliceSocket.emit('sendMessage', { content: 'spoofed', receiverId: bob.id });

    await new Promise((r) => setTimeout(r, 300));
    expect(bobSaw).toEqual([]);
    expect(aliceSocket.connected).toBe(true);
  });
});
