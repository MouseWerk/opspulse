import { LineChart } from 'echarts/charts';
import { GridComponent, MarkLineComponent, TooltipComponent } from 'echarts/components';
import * as echarts from 'echarts/core';
import { CanvasRenderer } from 'echarts/renderers';
import { useEffect, useRef } from 'react';
import { cn } from '@/lib/cn';
import { clock, dateTime } from '@/lib/format';
import { token, useTheme } from '@/lib/theme';

echarts.use([LineChart, GridComponent, TooltipComponent, MarkLineComponent, CanvasRenderer]);

export interface Series { name: string; data: [number, number][]; dashed?: boolean }

/** Zeitreihe aus den Tokens: ruhige Linie, Schwellen gestrichelt, Werte in Mono. */
export function TimeSeriesChart({ series, max, unit, thresholds, label, small, spanHours }: { series: Series[]; max?: number; unit: (v: number) => string; thresholds?: { value: number; label: string }[]; label: string; small?: boolean; spanHours: number }) {
  const el = useRef<HTMLDivElement>(null);
  const chart = useRef<echarts.ECharts | null>(null);
  const { resolved } = useTheme();

  useEffect(() => {
    if (!el.current) return;
    const c = echarts.init(el.current, undefined, { renderer: 'canvas' });
    chart.current = c;
    const ro = new ResizeObserver(() => c.resize());
    ro.observe(el.current);
    return () => {
      ro.disconnect();
      c.dispose();
    };
  }, []);

  useEffect(() => {
    const c = chart.current;
    if (!c) return;
    const mono = token('--font-mono');
    const colors = [token('--text-muted'), token('--accent'), token('--paused'), token('--warn')];
    c.setOption(
      {
        animation: false,
        grid: { left: 8, right: 12, top: 12, bottom: 4, containLabel: true },
        textStyle: { fontFamily: token('--font-sans') },
        tooltip: {
          trigger: 'axis',
          backgroundColor: token('--surface-3'),
          borderColor: token('--border-strong'),
          textStyle: { color: token('--text'), fontFamily: mono, fontSize: 12 },
          axisPointer: { lineStyle: { color: token('--border-control') } },
          formatter: (params: unknown) => {
            const list = params as { seriesName: string; value: [number, number]; marker: string }[];
            const first = list[0];
            if (!first) return '';
            return [dateTime(new Date(first.value[0]), true), ...list.map((p) => `${p.marker} ${p.seriesName}: ${unit(p.value[1])}`)].join('<br>');
          },
        },
        xAxis: {
          type: 'time',
          axisLine: { lineStyle: { color: token('--border-strong') } },
          axisTick: { show: false },
          axisLabel: { color: token('--text-subtle'), fontFamily: mono, fontSize: 11, hideOverlap: true, formatter: (v: number) => (spanHours > 48 ? dateTime(new Date(v)) : clock(new Date(v), false)) },
          splitLine: { show: false },
        },
        yAxis: {
          type: 'value',
          min: 0,
          max,
          splitNumber: small ? 2 : 4,
          // Bei Prozent feste Schritte, sonst steht 90 % dicht unter 100 %.
          interval: max === 100 ? (small ? 50 : 25) : undefined,
          axisLabel: { color: token('--text-subtle'), fontFamily: mono, fontSize: 11, formatter: (v: number) => unit(v) },
          splitLine: { lineStyle: { color: token('--border') } },
        },
        series: series.map((s, i) => ({
          name: s.name,
          type: 'line',
          data: s.data,
          showSymbol: false,
          lineStyle: { width: 1.5, color: colors[i % colors.length], type: s.dashed ? 'dashed' : 'solid' },
          itemStyle: { color: colors[i % colors.length] },
          areaStyle: i === 0 ? { color: token('--bg-active'), opacity: 0.55 } : undefined,
          markLine:
            i === 0 && thresholds?.length
              ? {
                  silent: true,
                  symbol: 'none',
                  lineStyle: { type: 'dashed', color: token('--warn') },
                  label: { color: token('--warn'), fontFamily: mono, fontSize: 11, formatter: (p: { name: string }) => p.name, position: 'insideEndTop' },
                  data: thresholds.map((t) => ({ yAxis: t.value, name: t.label })),
                }
              : undefined,
        })),
      },
      true,
    );
  }, [series, max, unit, thresholds, small, resolved, spanHours]);

  const empty = series.every((s) => s.data.length === 0);
  return (
    <div className="chart-wrap">
      <div ref={el} className={cn('chart', small && 'small', empty && 'is-empty')} role="img" aria-label={label} />
      {empty && <p className="chart-empty">Keine Messwerte in diesem Zeitraum.</p>}
    </div>
  );
}
