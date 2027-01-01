package main

import (
	"context"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"regexp"
	"strings"
	"syscall"
	"time"

	"pc-relay/relay/internal/hub"
)

const (
	maxPushBodyBytes   = 32 * 1024 // 32 KiB upper bound for a single encrypted notification
	minEnvelopeBytes   = 1 + 12 + 16
	heartbeatInterval  = 25 * time.Second
	shutdownGraceDelay = 5 * time.Second
)

var validChannelID = regexp.MustCompile(`^[a-zA-Z0-9_-]{16,64}$`)

type pushRequest struct {
	ID       string `json:"id"`
	Envelope string `json:"envelope"`
}

func main() {
	defaultAddr := envOrDefault("PC_RELAY_ADDR", ":8080")
	defaultToken := os.Getenv("PC_RELAY_AUTH_TOKEN")

	addr := flag.String("addr", defaultAddr, "HTTP listen address")
	authToken := flag.String("auth-token", defaultToken, "Optional Bearer token required for /v1 endpoints")
	flag.Parse()

	logger := slog.New(slog.NewTextHandler(os.Stdout, &slog.HandlerOptions{Level: slog.LevelInfo}))
	h := hub.New()

	mux := http.NewServeMux()
	mux.HandleFunc("GET /healthz", func(w http.ResponseWriter, r *http.Request) {
		ch, subs := h.Stats()
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":          true,
			"channels":    ch,
			"subscribers": subs,
		})
	})

	mux.HandleFunc("POST /v1/channels/{channelId}/push", requireAuth(*authToken, func(w http.ResponseWriter, r *http.Request) {
		handlePush(w, r, h, logger)
	}))
	mux.HandleFunc("GET /v1/channels/{channelId}/stream", requireAuth(*authToken, func(w http.ResponseWriter, r *http.Request) {
		handleStream(w, r, h, logger)
	}))

	srv := &http.Server{
		Addr:              *addr,
		Handler:           mux,
		ReadHeaderTimeout: 10 * time.Second,
	}

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	go func() {
		logger.Info("pc-relay server started", "addr", *addr, "auth_enabled", *authToken != "")
		if err := srv.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
			logger.Error("server error", "err", err)
			os.Exit(1)
		}
	}()

	<-ctx.Done()
	logger.Info("shutting down server")
	shutdownCtx, cancel := context.WithTimeout(context.Background(), shutdownGraceDelay)
	defer cancel()
	if err := srv.Shutdown(shutdownCtx); err != nil {
		logger.Error("graceful shutdown failed", "err", err)
	}
}

func handlePush(w http.ResponseWriter, r *http.Request, h *hub.Hub, logger *slog.Logger) {
	channelID := r.PathValue("channelId")
	if !validChannelID.MatchString(channelID) {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": "invalid channel id"})
		return
	}

	r.Body = http.MaxBytesReader(w, r.Body, maxPushBodyBytes)
	body, err := io.ReadAll(r.Body)
	if err != nil {
		var maxBytesErr *http.MaxBytesError
		if errors.As(err, &maxBytesErr) {
			writeJSON(w, http.StatusRequestEntityTooLarge, map[string]any{"ok": false, "error": "payload too large"})
		} else {
			writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": "failed to read body"})
		}
		return
	}

	var req pushRequest
	if err := json.Unmarshal(body, &req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": "invalid json"})
		return
	}
	if strings.TrimSpace(req.ID) == "" || len(req.ID) > 128 {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": "invalid id"})
		return
	}

	rawEnv, err := base64.StdEncoding.DecodeString(req.Envelope)
	if err != nil || len(rawEnv) < minEnvelopeBytes || rawEnv[0] != 0x01 {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": "invalid envelope"})
		return
	}

	canonical, err := json.Marshal(req)
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]any{"ok": false, "error": "marshal error"})
		return
	}

	delivered := h.Publish(channelID, canonical)
	logger.Info("notification pushed", "channel", maskChannel(channelID), "msg_id", req.ID, "bytes", len(rawEnv), "delivered", delivered)
	writeJSON(w, http.StatusOK, map[string]any{
		"ok":        true,
		"delivered": delivered,
	})
}

func handleStream(w http.ResponseWriter, r *http.Request, h *hub.Hub, logger *slog.Logger) {
	channelID := r.PathValue("channelId")
	if !validChannelID.MatchString(channelID) {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": "invalid channel id"})
		return
	}

	device := strings.TrimSpace(r.URL.Query().Get("device"))
	if device == "" {
		device = "desktop"
	}

	rc := http.NewResponseController(w)
	// Disable write deadline for long-lived SSE connections.
	_ = rc.SetWriteDeadline(time.Time{})

	w.Header().Set("Content-Type", "text/event-stream; charset=utf-8")
	w.Header().Set("Cache-Control", "no-cache, no-transform")
	w.Header().Set("Connection", "keep-alive")
	w.Header().Set("X-Accel-Buffering", "no") // Prevent nginx from buffering SSE chunks.
	w.WriteHeader(http.StatusOK)

	if _, err := fmt.Fprint(w, ": connected\n\n"); err != nil {
		return
	}
	if err := rc.Flush(); err != nil {
		return
	}

	sub, unsubscribe := h.Subscribe(channelID, device)
	defer unsubscribe()

	logger.Info("desktop subscribed", "channel", maskChannel(channelID), "device", device)
	defer logger.Info("desktop disconnected", "channel", maskChannel(channelID), "device", device)

	ticker := time.NewTicker(heartbeatInterval)
	defer ticker.Stop()

	for {
		select {
		case <-r.Context().Done():
			return
		case <-ticker.C:
			if _, err := fmt.Fprint(w, ": ping\n\n"); err != nil {
				return
			}
			if err := rc.Flush(); err != nil {
				return
			}
		case payload := <-sub.Events:
			if _, err := fmt.Fprintf(w, "event: notification\ndata: %s\n\n", payload); err != nil {
				return
			}
			if err := rc.Flush(); err != nil {
				return
			}
		}
	}
}

func requireAuth(expectedToken string, next http.HandlerFunc) http.HandlerFunc {
	if expectedToken == "" {
		return next
	}
	expected := []byte(expectedToken)
	return func(w http.ResponseWriter, r *http.Request) {
		raw := r.Header.Get("Authorization")
		token, ok := strings.CutPrefix(raw, "Bearer ")
		if !ok || subtle.ConstantTimeCompare([]byte(token), expected) != 1 {
			writeJSON(w, http.StatusUnauthorized, map[string]any{"ok": false, "error": "unauthorized"})
			return
		}
		next(w, r)
	}
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func envOrDefault(key, fallback string) string {
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		return v
	}
	return fallback
}

func maskChannel(id string) string {
	if len(id) <= 8 {
		return "***"
	}
	return id[:4] + "..." + id[len(id)-4:]
}
