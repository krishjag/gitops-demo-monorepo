FROM node:20-alpine AS build
WORKDIR /app
COPY package.json ./
COPY src ./src
RUN npm run build

FROM node:20-alpine
WORKDIR /app
COPY --from=build /app/dist ./dist
LABEL com.azure.containerizationassist.createdby="containerization-assist"
RUN adduser -D -u 10001 appuser
USER appuser
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s CMD wget --spider -q http://127.0.0.1:8080/ || exit 1
CMD ["node", "dist/index.js"]
