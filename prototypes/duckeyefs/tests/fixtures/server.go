// A small Go file for the duckeyefs tests.
package server

import "context"

// DefaultMaxHeaderBytes is the most bytes a request's headers may take.
const DefaultMaxHeaderBytes = 1 << 20

type conn struct {
	server *Server
	remote string
}

// Server listens on Addr.
type Server struct {
	Addr string
}

func (c *conn) serve(ctx context.Context) {
	for {
		if err := c.readRequest(ctx); err != nil {
			return
		}
	}
}

func (c *conn) readRequest(ctx context.Context) error {
	return nil
}

// ListenAndServe listens on Addr and serves each connection.
func (s *Server) ListenAndServe() error {
	return nil
}

// ListenAndServe starts a server on addr.
func ListenAndServe(addr string) error {
	s := &Server{Addr: addr}
	return s.ListenAndServe()
}
