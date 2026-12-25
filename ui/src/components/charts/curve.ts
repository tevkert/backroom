import type { ChartCurve } from '@tanstack/charts'

type Point = readonly [number, number]

/**
 * A monotone cubic through the points (x increasing): smooth between data points, never above the
 * highest or below the lowest of two neighbours, so a smoothed line still reads true at each point.
 */
function smooth(points: readonly Point[]): string {
  const n = points.length
  if (n === 0) return ''
  const [x0, y0] = points[0]
  if (n === 1) return `M${x0},${y0}`
  if (n === 2) return `M${x0},${y0}L${points[1][0]},${points[1][1]}`
  // Each point's tangent: flat at a peak or a trough, else no steeper than the slopes around it.
  const slopes: number[] = []
  for (let i = 0; i < n - 1; i++) {
    const dx = points[i + 1][0] - points[i][0]
    slopes.push(dx === 0 ? 0 : (points[i + 1][1] - points[i][1]) / dx)
  }
  const tangents = points.map((_, i) => {
    if (i === 0 || i === n - 1) return 0
    const before = slopes[i - 1]
    const after = slopes[i]
    if (before * after <= 0) return 0
    const h0 = points[i][0] - points[i - 1][0]
    const h1 = points[i + 1][0] - points[i][0]
    const mean = (before * h1 + after * h0) / (h0 + h1)
    return Math.sign(before) * Math.min(Math.abs(before), Math.abs(after), 0.5 * Math.abs(mean)) * 2
  })
  // The ends follow the first and last segments' slopes, eased towards their neighbour's tangent.
  tangents[0] = (3 * slopes[0] - tangents[1]) / 2
  tangents[n - 1] = (3 * slopes[n - 2] - tangents[n - 2]) / 2
  let path = `M${x0},${y0}`
  for (let i = 0; i < n - 1; i++) {
    const [xa, ya] = points[i]
    const [xb, yb] = points[i + 1]
    const third = (xb - xa) / 3
    path += `C${xa + third},${ya + tangents[i] * third},${xb - third},${yb - tangents[i + 1] * third},${xb},${yb}`
  }
  return path
}

/** The smooth curve for a line, and for an area over a flat (or straight) base. */
export const smoothCurve: ChartCurve = {
  line: smooth,
  area: (top, bottom) => {
    if (!top.length) return ''
    const base = [...bottom].reverse().map(([x, y]) => `L${x},${y}`).join('')
    return `${smooth(top)}${base}Z`
  },
}
