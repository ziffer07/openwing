const MAX_SAMPLES = 1200;
const TELEMETRY_TIMEOUT_MS = 1500;

const indicator = document.getElementById("connection-indicator");
const connectionLabel = document.getElementById("connection-label");
let lastTelemetryAt = 0;
let socket;
let reconnectTimer;

const chartOptions = (label, color, yLabel) => ({
  type: "line",
  data: {
    datasets: [{
      label,
      data: [],
      borderColor: color,
      backgroundColor: `${color}22`,
      borderWidth: 2,
      pointRadius: 0,
      tension: 0.15,
      fill: true,
    }],
  },
  options: {
    animation: false,
    maintainAspectRatio: false,
    interaction: { intersect: false, mode: "index" },
    plugins: {
      legend: { display: false },
      tooltip: {
        callbacks: {
          title: (items) => `Simulation time: ${items[0].parsed.x.toFixed(2)} s`,
        },
      },
    },
    scales: {
      x: {
        type: "linear",
        title: { display: true, text: "Simulation time (s)" },
        grid: { color: "#293943" },
        ticks: { color: "#91a1ab", maxTicksLimit: 8 },
      },
      y: {
        title: { display: true, text: yLabel },
        grid: { color: "#293943" },
        ticks: { color: "#91a1ab", maxTicksLimit: 6 },
      },
    },
  },
});

const charts = {
  roll: new Chart(
    document.getElementById("roll-chart"),
    chartOptions("Roll", "#61b8f3", "Roll (°)"),
  ),
  pitch: new Chart(
    document.getElementById("pitch-chart"),
    chartOptions("Pitch", "#bd91f2", "Pitch (°)"),
  ),
  rollRate: new Chart(
    document.getElementById("roll-rate-chart"),
    chartOptions("Roll rate", "#56d6a0", "Roll rate (rad/s)"),
  ),
};

function setConnectionStatus(connected) {
  const telemetryFresh = lastTelemetryAt > 0
    && Date.now() - lastTelemetryAt < TELEMETRY_TIMEOUT_MS;
  const online = connected && telemetryFresh;

  indicator.className = `indicator ${online ? "online" : "offline"}`;
  connectionLabel.textContent = !connected
    ? "WebSocket disconnected"
    : telemetryFresh
      ? "Telemetry live"
      : "Waiting for telemetry";
}

function updateReadout(id, value, decimals) {
  document.getElementById(id).textContent = Number(value).toFixed(decimals);
}

function appendSample(chart, time, value) {
  const points = chart.data.datasets[0].data;
  points.push({ x: time, y: value });
  if (points.length > MAX_SAMPLES) {
    points.splice(0, points.length - MAX_SAMPLES);
  }
  chart.update("none");
}

function connect() {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  socket = new WebSocket(`${protocol}//${window.location.host}/ws`);

  socket.addEventListener("open", () => setConnectionStatus(true));
  socket.addEventListener("message", (event) => {
    const sample = JSON.parse(event.data);
    lastTelemetryAt = Date.now();

    updateReadout("airspeed", sample.airspeed, 1);
    updateReadout("altitude", sample.altitude, 1);
    updateReadout("roll", sample.roll, 1);
    updateReadout("pitch", sample.pitch, 1);
    updateReadout("heading", sample.heading, 1);
    updateReadout("sim-time", sample.time, 2);

    appendSample(charts.roll, sample.time, sample.roll);
    appendSample(charts.pitch, sample.time, sample.pitch);
    appendSample(charts.rollRate, sample.time, sample.roll_rate);
    setConnectionStatus(true);
  });
  socket.addEventListener("close", () => {
    setConnectionStatus(false);
    reconnectTimer = window.setTimeout(connect, 1500);
  });
  socket.addEventListener("error", () => socket.close());
}

window.setInterval(() => {
  setConnectionStatus(socket?.readyState === WebSocket.OPEN);
}, 500);

window.addEventListener("beforeunload", () => {
  window.clearTimeout(reconnectTimer);
  socket?.close();
});

connect();
