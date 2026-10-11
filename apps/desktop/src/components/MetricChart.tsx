import { useEffect, useRef, useState } from "react";
import * as echarts from "echarts/core";
import { LineChart } from "echarts/charts";
import { GridComponent, LegendComponent, TooltipComponent } from "echarts/components";
import { SVGRenderer } from "echarts/renderers";
import type { MetricHistoryPoint } from "../types";

echarts.use([LineChart, GridComponent, LegendComponent, TooltipComponent, SVGRenderer]);

export interface MetricChartSeries {
  name: string;
  color: string;
  points: MetricHistoryPoint[];
}

export function MetricChart({ points, color = "var(--accent)", compact = false, height = 78, series, unit = "percent" }: { points: MetricHistoryPoint[]; color?: string; compact?: boolean; height?: number; series?: MetricChartSeries[]; unit?: "percent" | "bytes" | "rate" }) {
  const elementRef = useRef<HTMLDivElement>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);
  const [responsiveHeight, setResponsiveHeight] = useState(height);

  useEffect(() => {
    const compactViewport = window.matchMedia("(max-width: 820px)");
    const updateHeight = () => setResponsiveHeight(!compact && compactViewport.matches ? Math.min(height, 96) : height);
    updateHeight();
    compactViewport.addEventListener("change", updateHeight);
    return () => compactViewport.removeEventListener("change", updateHeight);
  }, [compact, height]);

  useEffect(() => {
    if (!elementRef.current) return;
    const chart = echarts.init(elementRef.current, undefined, { renderer: "svg" });
    chartRef.current = chart;
    const observer = new ResizeObserver(() => chart.resize());
    observer.observe(elementRef.current);
    return () => { observer.disconnect(); chart.dispose(); chartRef.current = null; };
  }, []);

  useEffect(() => {
    const activeSeries = series?.length ? series : [{ name: "CPU", color, points }];
    const formatValue = (value: number) => {
      if (unit === "percent") return `${value.toFixed(1)}%`;
      const units = unit === "rate" ? ["B/s", "KB/s", "MB/s", "GB/s"] : ["B", "KB", "MB", "GB"];
      let number = value;
      let index = 0;
      while (number >= 1024 && index < units.length - 1) { number /= 1024; index += 1; }
      return `${number.toFixed(index > 1 ? 1 : 0)} ${units[index]}`;
    };
    chartRef.current?.setOption({
      animation: false,
      grid: { left: compact ? 0 : 42, right: compact ? 0 : 10, top: compact ? 4 : series?.length ? 42 : 14, bottom: compact ? 2 : 28 },
      xAxis: {
        type: "category",
        boundaryGap: false,
        data: points.map((point) => point.timestamp),
        show: !compact,
        axisLabel: { color: "#8b8e95", fontSize: 10, hideOverlap: true, formatter: (_value: string, index: number) => index === 0 || index === points.length - 1 ? new Date(points[index].timestamp).toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit" }) : "" },
        axisLine: { show: false },
        axisTick: { show: false },
        splitLine: { show: false },
      },
      yAxis: {
        type: "value",
        min: 0,
        max: unit === "percent" ? 100 : undefined,
        show: !compact,
        axisLabel: { color: "#9a9da3", fontSize: 10, formatter: (value: number) => formatValue(value) },
        axisLine: { show: false },
        axisTick: { show: false },
        splitLine: { lineStyle: { color: "rgba(126,132,145,.13)", type: "dashed" } },
      },
      legend: !compact && series?.length ? { top: 0, left: 42, textStyle: { color: "#8b8e95", fontSize: 10 }, itemWidth: 12, itemHeight: 7 } : undefined,
      tooltip: compact ? undefined : { trigger: "axis", backgroundColor: "rgba(24,25,28,.94)", borderWidth: 0, textStyle: { color: "#fff", fontSize: 11 }, formatter: (items: unknown) => {
        const entries = items as Array<{ axisValue: string; data: number | null; seriesName: string }>;
        const time = entries[0]?.axisValue;
        return `${new Date(time).toLocaleTimeString("ko-KR")}<br/>${entries.map((item) => `${item.seriesName} ${item.data == null ? "—" : formatValue(Number(item.data))}`).join("<br/>")}`;
      } },
      series: activeSeries.map((entry) => ({
        name: entry.name,
        type: "line",
        data: entry.points.map((point) => Number.isFinite(point.value) ? point.value : null),
        showSymbol: false,
        smooth: 0.25,
        connectNulls: false,
        lineStyle: { color: entry.color, width: compact ? 1.8 : 2.2 },
        areaStyle: compact ? { color: `${entry.color}14` } : undefined,
      })),
    }, true);
  }, [points, color, compact, series, unit]);

  return <div ref={elementRef} className={compact ? "metric-chart-compact" : "metric-chart"} style={{ height: responsiveHeight }} aria-label="CPU 사용률 기록" role="img"/>;
}
