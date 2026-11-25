import { useLayoutEffect, useRef } from 'react';
import { Box, Paper, Typography } from '@mui/material';
import type { LogEntry } from '../types/app';

interface LogPanelProps {
  logs: LogEntry[];
}

const BOTTOM_THRESHOLD = 24;

export function LogPanel({ logs }: LogPanelProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  // 只有新日志到达前视图停留在底部时才自动跟随；用户上翻查看历史时不打断
  const stickToBottomRef = useRef(true);

  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!container || !stickToBottomRef.current) {
      return;
    }

    container.scrollTop = container.scrollHeight;
  }, [logs]);

  const handleScroll = () => {
    const container = containerRef.current;
    if (!container) {
      return;
    }

    stickToBottomRef.current =
      container.scrollHeight - container.scrollTop - container.clientHeight < BOTTOM_THRESHOLD;
  };

  return (
    <Paper elevation={2} sx={{ p: 1.5, flex: 1, maxWidth: '100%', minHeight: 0, display: 'flex', overflow: 'hidden' }}>
      <Box
        ref={containerRef}
        onScroll={handleScroll}
        sx={{
          flex: 1,
          minHeight: 64,
          overflowY: 'auto',
          border: '1px solid',
          borderColor: 'divider',
          borderRadius: 1,
          p: 0.75,
          boxSizing: 'border-box',
          backgroundColor: 'background.default',
        }}
      >
        {logs.map((log) => (
          <Typography
            key={log.id}
            variant="body2"
            sx={{
              fontFamily: 'monospace',
              fontSize: '0.7rem',
              py: 0.15,
              lineHeight: 1.4,
            }}
          >
            [{log.timestamp}] {log.message}
          </Typography>
        ))}
      </Box>
    </Paper>
  );
}
