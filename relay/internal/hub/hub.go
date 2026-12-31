package hub

import (
	"sync"
)

// Subscriber represents one connected desktop SSE client.
type Subscriber struct {
	Device string
	Events chan []byte
}

// Hub routes opaque encrypted notification payloads from Android publishers
// to all online desktop subscribers sharing a channel ID.
type Hub struct {
	mu       sync.RWMutex
	channels map[string]map[*Subscriber]struct{}
}

func New() *Hub {
	return &Hub{
		channels: make(map[string]map[*Subscriber]struct{}),
	}
}

// Subscribe registers a desktop listener on channelID and returns it alongside an unsubscribe callback.
func (h *Hub) Subscribe(channelID, device string) (*Subscriber, func()) {
	sub := &Subscriber{
		Device: device,
		Events: make(chan []byte, 32),
	}

	h.mu.Lock()
	subs, ok := h.channels[channelID]
	if !ok {
		subs = make(map[*Subscriber]struct{})
		h.channels[channelID] = subs
	}
	subs[sub] = struct{}{}
	h.mu.Unlock()

	var once sync.Once
	unsubscribe := func() {
		once.Do(func() {
			h.mu.Lock()
			if subs, ok := h.channels[channelID]; ok {
				delete(subs, sub)
				if len(subs) == 0 {
					delete(h.channels, channelID)
				}
			}
			h.mu.Unlock()
		})
	}
	return sub, unsubscribe
}

// Publish broadcasts raw JSON payload bytes to every subscriber on channelID.
// Slow subscribers whose buffers are full are skipped instead of blocking the publisher.
func (h *Hub) Publish(channelID string, payload []byte) int {
	h.mu.RLock()
	subs := h.channels[channelID]
	if len(subs) == 0 {
		h.mu.RUnlock()
		return 0
	}

	delivered := 0
	for sub := range subs {
		select {
		case sub.Events <- payload:
			delivered++
		default:
		}
	}
	h.mu.RUnlock()
	return delivered
}

// Stats returns active channel and subscriber counts for observability.
func (h *Hub) Stats() (channels, subscribers int) {
	h.mu.RLock()
	defer h.mu.RUnlock()
	channels = len(h.channels)
	for _, subs := range h.channels {
		subscribers += len(subs)
	}
	return channels, subscribers
}
